//! Session subscriptions and admitted entries for each tested instance.

use super::{execution::Snapshot, *};
use client::{
    presence::{Grant, fields},
    release::Release,
    views,
};
use commonfabric_core_exec::cfc::readable;
use commonfabric_core_kernel::{Label, join_labels};

struct Entry {
    number: u64,
    label: Label,
    value: Datum,
}

#[derive(Default)]
pub(super) struct Room {
    grants: Map<usize, Grant>,
    entries: Map<usize, Entry>,
    last_number: u64,
}

fn admitted(grants: &Map<usize, Grant>, actor: usize, label: &Label) -> bool {
    grants
        .get(&actor)
        .is_some_and(|g| g.writable && g.flows(label))
        && grants
            .values()
            .filter(|g| g.readable)
            .all(|g| g.accepts_label(label))
}

impl Room {
    fn recheck(&mut self) {
        self.entries
            .retain(|actor, entry| admitted(&self.grants, *actor, &entry.label));
    }

    fn publish(
        &mut self,
        actor: usize,
        field: &FieldUse,
        plan: &ExecutablePlan,
        snap: &Snapshot,
        labels: &mut LabelDictionary,
    ) -> Result<()> {
        let key = client::session_key(snap.policy.instance, field.relation, snap.policy.partition);
        let Some(datum) = snap
            .world
            .rows
            .get(&key)
            .and_then(|r| r.fields.get(&field.field))
        else {
            if admitted(&self.grants, actor, &Label::default()) {
                self.entries.remove(&actor);
            }
            return Ok(());
        };
        // A viewer-relative floor must travel with even a literal publication.
        let mut publication = datum.clone();
        let declared = &snap.world.field_labels[&(field.relation, field.field)];
        publication.label = labels.join_ids(&datum.label, declared).map_err(debug)?;
        let ty = &plan.relations[&field.relation].fields[&field.field].ty;
        let packed = views::Field::pack(plan, ty, &publication, labels).map_err(debug)?;
        let label = packed
            .labels
            .iter()
            .fold(Label::default(), |label, part| join_labels(&label, part));
        if !admitted(&self.grants, actor, &label) {
            return Ok(());
        }
        if packed.value.is_none() {
            self.entries.remove(&actor);
            return Ok(());
        }
        let mut value = match &*datum.value {
            Value::Some(inner) => inner.clone(),
            _ => datum.clone(),
        };
        value.label = labels.intern(label.clone()).map_err(debug)?;
        let number = self.entries.get(&actor).map_or_else(
            || {
                self.last_number += 1;
                self.last_number
            },
            |entry| entry.number,
        );
        self.entries.insert(
            actor,
            Entry {
                number,
                label,
                value,
            },
        );
        Ok(())
    }
}

impl Runner<'_> {
    fn renew_presence(&mut self, actor: usize) {
        let lease = commonfabric_core_server::lifecycle::SessionConfig::default().lifetime_ms;
        self.presence_leases
            .insert(actor, self.time.saturating_add(lease as i64));
    }

    /// The test clock advances without heartbeats. Expiration ends every
    /// subscription of the session and discards its local presence values.
    pub(super) fn expire_presence(&mut self) {
        self.presence_leases.retain(|actor, expiry| {
            if self.time < *expiry {
                return true;
            }
            for instance in &mut self.instances {
                for room in instance.rooms.values_mut() {
                    room.grants.remove(actor);
                    room.entries.remove(actor);
                }
                if let Some(rows) = instance.sessions.get_mut(actor) {
                    let plan = instance.plan.verified();
                    rows.retain(|key, _| !plan.relations[&key.relation].presence());
                }
            }
            false
        });
    }

    pub(super) fn subscribe_presence(
        &mut self,
        actor: usize,
        index: usize,
        view: ViewId,
        snap: &Snapshot,
    ) -> Result<()> {
        let instance = &mut self.instances[index];
        let plan = instance.plan.verified();
        let mut joined = false;
        for field in fields(&plan, &snap.policy, view) {
            if plan.relations[&field.relation].fields[&field.field].storage
                != StorageClass::Presence
            {
                continue;
            }
            let room = instance.rooms.entry(field.clone()).or_default();
            if room.grants.get(&actor).is_some_and(|grant| grant.readable) {
                continue;
            }
            let grant = snap.grant(&plan, &field, &mut self.labels)?;
            room.grants.insert(actor, grant);
            room.recheck();
            room.publish(actor, &field, &plan, snap, &mut self.labels)?;
            joined = true;
        }
        if joined {
            self.renew_presence(actor);
        }
        Ok(())
    }

    /// Refresh all subscriptions at the same committed position before
    /// checking live entries and republishing to the new audience.
    pub(super) fn refresh_presence(&mut self, index: usize) -> Result<()> {
        let peers: PlanKeys<_> = self.instances[index]
            .rooms
            .values()
            .flat_map(|room| room.grants.keys().copied())
            .collect();
        let mut reentries = Vec::new();
        for peer in peers {
            let snap = self.local_snapshot(peer, index)?;
            let instance = &mut self.instances[index];
            let plan = instance.plan.verified();
            let mut restored = Vec::new();
            for (field, room) in &mut instance.rooms {
                if let Some(grant) = room.grants.get_mut(&peer) {
                    let next = snap.grant(&plan, field, &mut self.labels)?;
                    if !grant.writable && next.writable {
                        restored.push(field.clone());
                    }
                    *grant = next;
                }
            }
            if !restored.is_empty() {
                reentries.push((peer, snap, restored));
            }
        }
        let instance = &mut self.instances[index];
        for room in instance.rooms.values_mut() {
            room.recheck();
        }
        let plan = instance.plan.verified();
        for (peer, snap, restored) in reentries {
            for field in restored {
                let room = instance.rooms.get_mut(&field).unwrap();
                room.publish(peer, &field, &plan, &snap, &mut self.labels)?;
            }
        }
        Ok(())
    }

    pub(super) fn publish_presence(
        &mut self,
        actor: usize,
        index: usize,
        changed: &PlanKeys<RelationId>,
    ) -> Result<()> {
        let snap = self.local_snapshot(actor, index)?;
        let instance = &mut self.instances[index];
        let plan = instance.plan.verified();
        for (field, room) in &mut instance.rooms {
            if changed.contains(&field.relation) && room.grants.contains_key(&actor) {
                room.publish(actor, field, &plan, &snap, &mut self.labels)?;
            }
        }
        self.renew_presence(actor);
        Ok(())
    }

    /// Entry zero belongs to the evaluator's local session row.
    pub(super) fn project_presence(
        &mut self,
        actor: usize,
        index: usize,
        snap: &mut Snapshot,
    ) -> Result<()> {
        for (field, room) in &self.instances[index].rooms {
            if !room.grants.get(&actor).is_some_and(|grant| grant.readable) {
                continue;
            }
            for (&peer, entry) in &room.entries {
                if actor != peer
                    && readable(&entry.value, &snap.display, &mut self.labels).map_err(debug)?
                {
                    let principal = self.actors[self.session_principals[peer]].key.did();
                    snap.world
                        .presence
                        .entry(field.clone())
                        .or_default()
                        .insert(
                            entry.number,
                            (principal.as_str().into(), entry.value.clone()),
                        );
                }
            }
        }
        Ok(())
    }
}

impl Snapshot {
    fn grant(
        &self,
        plan: &commonfabric_core_exec::VerifiedPlan,
        field: &FieldUse,
        labels: &mut LabelDictionary,
    ) -> Result<Grant> {
        Release {
            plan,
            session: &self.browser,
            policy: &self.policy,
        }
        .presence_grant(
            self.policy.viewer_role.ok_or("missing role")?,
            &self.world,
            &self.display,
            field,
            labels,
        )
        .map_err(debug)
    }
}
