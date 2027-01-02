//! Reads an instance's exports for a consumer on another server.

use super::{
    super::{
        create::{Live, Shared, Turn},
        views,
    },
    compose::{Observation, Program, Trail},
    *,
};
use crate::{
    directory::remote::{Pass, SourceCut},
    exec_core::{PublishedSpaceHead, composition::Unreadable, roots::Snapshot},
    interconnect::GateRefusal,
};
use commonfabric_core_exec::{Datum, Value, client::views::Field};
use commonfabric_core_kernel::{Label, join_confidentiality};
use std::{collections::BTreeSet, sync::Weak};

type SpaceId = [u8; 32];

/// One turn of a source space, read as `peer`.
pub(crate) struct SourceRead<'a> {
    live: &'a Live,
    peer: &'a Peer,
    /// The spaces the derivation crossed to get here, outermost first.
    path: &'a [SpaceId],
    head: Arc<PublishedSpaceHead>,
}

/// The exports `peer` may read of one instance, or why each is missing.
pub(crate) struct Exports {
    /// The plan that declares the exports in `fields`.
    pub plan: PlanHash,
    /// Who may read the space the exports come from, and the inputs through
    /// which the instance passes them on.
    pub audience: Label,
    pub fields: BTreeMap<String, Field>,
    pub missing: BTreeMap<String, Missing>,
    /// The generation and position read of each deeper source.
    pub sources: BTreeMap<SpaceId, (u64, u64)>,
    /// The most levels that the read had open below the instance.
    pub levels: usize,
    pub basis: Basis,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Missing {
    /// A source it reads was busy, elsewhere or closed after a failure.
    Waiting,
    /// Another plan of the instance's delegation chain declares it, or it goes
    /// with the label of another input.
    Separate,
    /// It does not exist, the peer may not read it, or it cannot leave.
    Unavailable,
}

/// What a read depended on.
pub(crate) struct Basis {
    heads: BTreeMap<SpaceId, SourceCut>,
    homes: BTreeMap<SpaceId, Option<Weak<Snapshot>>>,
    /// When the result stops holding, in milliseconds since the epoch.
    expires: Option<u64>,
    /// When the read began, on the same clock.
    read_at: u64,
    /// Every other space that can change the result, including busy ones.
    dependencies: BTreeSet<SpaceId>,
    /// The sources that were busy or elsewhere.
    pub busy: BTreeSet<SpaceId>,
}

impl Basis {
    /// The spaces whose commits can change the result.
    pub(crate) fn spaces(&self) -> impl Iterator<Item = SpaceId> {
        self.heads
            .keys()
            .chain(self.homes.keys())
            .chain(&self.dependencies)
            .copied()
    }

    /// Whether reading again would give the same result.
    pub(crate) fn current(&self, directory: &Shared) -> bool {
        self.busy.is_empty()
            && self.expires.is_none_or(|end| crate::lifecycle::now() < end)
            && self.unchanged(directory)
            // A space that was absent when it was read can appear later.
            && self
                .dependencies
                .iter()
                .all(|id| self.heads.contains_key(id) || directory.heads.get(*id).is_none())
    }

    /// How long the result still holds, if time alone ends it. A result that
    /// had expired when it was read has nothing to wait for.
    pub(crate) fn remaining(&self) -> Option<std::time::Duration> {
        let end = self.expires.filter(|&end| end > self.read_at)?;
        Some(std::time::Duration::from_millis(
            end.saturating_sub(crate::lifecycle::now()),
        ))
    }

    /// Whether every space that was read is still at the state it was read
    /// at. It says nothing about the sources that could not be read.
    pub(crate) fn unchanged(&self, directory: &Shared) -> bool {
        let same = |old: &SourceCut, id| {
            directory
                .heads
                .get(id)
                .is_some_and(|head| old.is_head(&head))
        };
        self.heads.iter().all(|(&id, old)| same(old, id))
            && self.homes.iter().all(|(&id, old)| {
                match (old, directory.homes.get(id).as_ref().map(Arc::downgrade)) {
                    (Some(old), Some(new)) => old.ptr_eq(&new),
                    (None, None) => true,
                    _ => false,
                }
            })
    }
}

/// Gives a space the reading state of one outside read, and restores its own
/// afterwards.
pub(in crate::directory) struct Isolated<'a> {
    notes: &'a ReadNotes,
    state: ReadingState,
}

#[derive(Default)]
struct ReadingState {
    held: Vec<SpaceId>,
    observed: BTreeMap<SpaceId, Observation>,
    attempt: Attempt,
    cuts: BTreeSet<SpaceId>,
    sources: BTreeMap<SpaceId, Turn>,
    remote: Pass,
}

impl ReadingState {
    fn swap(&mut self, notes: &ReadNotes) {
        std::mem::swap(&mut self.held, &mut notes.held.borrow_mut());
        std::mem::swap(&mut self.observed, &mut notes.observed.borrow_mut());
        self.attempt.swap(notes);
        std::mem::swap(&mut self.cuts, &mut notes.cuts.borrow_mut());
        std::mem::swap(&mut self.sources, &mut notes.sources.borrow_mut());
        std::mem::swap(&mut self.remote, &mut notes.remote.borrow_mut());
    }
}

impl<'a> Isolated<'a> {
    pub(in crate::directory) fn new(notes: &'a ReadNotes, path: &[SpaceId]) -> Self {
        let mut state = ReadingState {
            held: path.to_vec(),
            ..Default::default()
        };
        state.swap(notes);
        Self { notes, state }
    }

    /// Takes what the read recorded so far, and releases its source turns.
    fn finish(self) -> ReadingState {
        let mut read = ReadingState::default();
        read.swap(self.notes);
        read.sources.clear();
        // This server does not read through a third one for a peer.
        read.attempt.busy.append(&mut read.remote.touched);
        read
    }
}

impl Drop for Isolated<'_> {
    fn drop(&mut self) {
        self.state.swap(self.notes);
    }
}

impl Shared {
    /// Waits for `id`'s writer and the gate's admission. The admission keeps
    /// a move or eviction of the space waiting until the turn ends.
    pub(crate) async fn source_turn(&self, id: SpaceId) -> Result<Turn, GateRefusal> {
        let mut turn = self.projection_turn(id).await;
        turn.permit = self.admit_local(id)?;
        Ok(turn)
    }

    /// Resolves once `id` can be read here, if it ever can.
    pub(crate) async fn source_ready(&self, id: SpaceId) {
        if self.turn_once_admitted(id).await.is_none() {
            std::future::pending::<()>().await;
        }
    }

    /// Reads `turn`'s space as `peer`. Returns `None` alike for a space that
    /// is unknown, deleted, or closed to `peer` (ADDR-15).
    pub(crate) fn read_source<T>(
        &self,
        turn: &mut Turn,
        peer: &Peer,
        path: &[SpaceId],
        read: impl FnOnce(&SourceRead<'_>) -> T,
    ) -> HostResult<Option<T>> {
        let id = turn.id;
        self.wake_as(&mut turn.slot, id, peer, None)?;
        let Some(live) = turn.slot.live.as_deref() else {
            return Ok(None);
        };
        if !peer.read_access(live).is_some_and(|role| role.can_read()) {
            return Ok(None);
        }
        let head = self.heads.get(id).ok_or("Unpublished space")?;
        let result = read(&SourceRead {
            live,
            peer,
            path,
            head,
        });
        // A reader on another server keeps the space open as a local one does.
        turn.slot.last_activity = std::time::Instant::now();
        Ok(Some(result))
    }
}

impl SourceRead<'_> {
    /// The generation and position this turn reads.
    pub(crate) fn position(&self) -> (u64, u64) {
        let positions = self.head.root.positions();
        (positions.generation, positions.batch)
    }

    /// The canonical bytes of an installed plan.
    pub(crate) fn plan(&self, hash: PlanHash) -> Option<Vec<u8>> {
        self.live.core.executable_bytes(hash).ok().flatten()
    }

    /// Reads the exports called `names` for a reader with `open_levels` levels
    /// open. Returns `None` alike for an instance that is absent or withheld.
    pub(crate) fn exports(
        &self,
        instance: [u8; 32],
        names: &BTreeSet<String>,
        open_levels: usize,
    ) -> Option<Exports> {
        let read_at = crate::lifecycle::now();
        let isolated = Isolated::new(&self.live.notes, self.path);
        self.live.notes.remote.borrow_mut().exporting = true;
        let mut audience = views::members_label(self.live);
        // An empty clause admits no one.
        if audience.confidentiality.iter().any(Vec::is_empty) {
            return None;
        }
        let mut missing = BTreeMap::new();
        let (owner, installed, path) = self.declaring(instance, names, &mut missing)?;
        audience.confidentiality =
            join_confidentiality(&audience.confidentiality, &path.confidentiality);
        // The reader has at least one level open in each space of the path.
        let above = open_levels.max(self.path.len());
        let projected = self.project(owner, above, &installed, &audience, names, &mut missing);
        self.live
            .notes
            .foreign
            .borrow_mut()
            .retain(|(peer, ..), _| *peer != self.peer.id);
        let read = isolated.finish();
        let (mut fields, expiry, levels) = match projected {
            Some(projected) => projected,
            None if read.attempt.busy.is_empty() => return None,
            None => Default::default(),
        };
        if !read.attempt.busy.is_empty() {
            // An export can hide a busy source behind a default, so none of
            // them is known to be complete.
            fields.clear();
            missing = names
                .iter()
                .map(|name| {
                    let reason = match missing.get(name) {
                        Some(Missing::Separate) => Missing::Separate,
                        _ => Missing::Waiting,
                    };
                    (name.clone(), reason)
                })
                .collect();
        }
        let space = self.live.core.space_id();
        // Loading a cold relation can republish the same position, so the
        // basis names the head that the read left.
        let head = self
            .live
            .application
            .directory
            .upgrade()
            .and_then(|directory| directory.heads.get(space))?;
        let mut heads: BTreeMap<_, _> = read
            .observed
            .iter()
            .map(|(&id, observed)| (id, observed.cut.clone()))
            .collect();
        heads.insert(space, SourceCut::local(&head));
        let homes = self.homes(&installed);
        let mut dependencies: BTreeSet<_> = read.attempt.all().collect();
        dependencies.extend(
            homes
                .keys()
                .filter(|&&id| self.live.application.homes.waits(id)),
        );
        Some(Exports {
            plan: installed.hash,
            audience,
            fields,
            missing,
            sources: read
                .observed
                .into_iter()
                .filter(|(id, _)| *id != space)
                .map(|(id, observed)| (id, (observed.basis.generation, observed.basis.position)))
                .collect(),
            levels,
            basis: Basis {
                heads,
                homes,
                // The expiry names the last whole second that is current.
                expires: expiry.0.map(|second| {
                    u64::try_from(second.saturating_add(1))
                        .unwrap_or(0)
                        .saturating_mul(1000)
                }),
                read_at,
                dependencies,
                busy: read.attempt.busy,
            },
        })
    }

    /// Finds the instance and plan that declare the first of `names` that any
    /// plan does, and the label of the inputs that lead to the first name whose
    /// lookup succeeds. A delegating instance inherits exports from others, and
    /// one read covers one plan and one such label. A name with another label is
    /// separate, whether or not a plan declares it.
    fn declaring(
        &self,
        instance: [u8; 32],
        names: &BTreeSet<String>,
        missing: &mut BTreeMap<String, Missing>,
    ) -> Option<([u8; 32], InstancePlan, Label)> {
        let visible = |plan: &InstancePlan| plan.existence == Default::default();
        let installed = self
            .live
            .instance_plan(self.peer, instance, None)
            .filter(visible)?;
        if installed.plan.interface.delegate.is_none() {
            return Some((instance, installed, Label::default()));
        }
        let mut declaring: Option<([u8; 32], InstancePlan)> = None;
        let mut label = None;
        let person = self.live.path_reader(self.peer, None);
        for name in names {
            let name_of = export_name(name);
            let passed = self
                .live
                .member_owner(self.peer, &person, instance, &name_of);
            let Ok(passed) = passed else {
                missing.insert(name.clone(), Missing::Unavailable);
                continue;
            };
            let (owner, path) = (passed.owner, passed.label);
            if *label.get_or_insert_with(|| path.clone()) != path {
                missing.insert(name.clone(), Missing::Separate);
                continue;
            }
            match (&declaring, owner.filter(|(_, plan)| visible(plan))) {
                (_, None) => {
                    missing.insert(name.clone(), Missing::Unavailable);
                }
                (None, Some(owner)) => declaring = Some(owner),
                (Some((first, _)), Some((owner, _))) if *first == owner => (),
                (Some(_), Some(_)) => {
                    missing.insert(name.clone(), Missing::Separate);
                }
            }
        }
        let (owner, plan) = declaring.unwrap_or((instance, installed));
        Some((owner, plan, label.unwrap_or_default()))
    }

    /// Evaluates the exports with the peer's session, as a consumer in this
    /// directory would.
    fn project(
        &self,
        instance: [u8; 32],
        above: usize,
        installed: &InstancePlan,
        audience: &Label,
        names: &BTreeSet<String>,
        missing: &mut BTreeMap<String, Missing>,
    ) -> Option<(BTreeMap<String, Field>, ProviderExpiry, usize)> {
        let live = self.live;
        let program = Program::load(live, installed)?;
        let declaration = program.declaration();
        let mut execution = live.execution();
        execution.capture = Some(Capture::Provider);
        let current = execution.project_with(
            self.peer.session.principal,
            Some(self.peer),
            instance,
            installed,
            true,
            &mut LabelDictionary::new(),
            None,
            self.peer.limit(live).as_ref(),
        )?;
        let trail = Trail::under(above, instance);
        let (nested, levels) = trail
            .levels_of(|| live.compose_projection(self.peer, installed, true, current, &trail));
        let mut nested = nested?;
        // What did not fit was not opened.
        let levels = levels.min(trail.room());
        let (session, display) = nested
            .policy
            .session(&nested.session, 0, &nested.labels)
            .ok()?;
        let frame = nested.frame(installed.hash)?;
        let mut labels = LabelDictionary::new();
        let audience = labels.intern(audience.clone()).ok()?;
        let mut counters = Default::default();
        let mut fields = BTreeMap::new();
        for name in names {
            if missing.contains_key(name) {
                continue;
            }
            let field = (|| {
                let requested = export_name(name);
                let output = declaration
                    .plan
                    .interface
                    .outputs
                    .values()
                    .find(|output| output.name.accepts(&requested))?;
                let column = output
                    .fields
                    .values()
                    .find(|field| field.name.current == output.name.current)?;
                let current = String::from_utf16(&output.name.current.to_utf16()).ok()?;
                let export = frame
                    .export_member(
                        &declaration,
                        &live.application.identity,
                        &mut nested.labels,
                        &current,
                        None,
                        &mut counters,
                    )
                    .ok()?;
                let (datum, waiting) = match export {
                    Ok(export) => (export.datum, false),
                    Err(Unreadable::Syncing(reason)) => {
                        (Datum::new(Value::Undefined, reason), true)
                    }
                    Err(_) => return None,
                };
                // Check each part of the source field before it gets the
                // receiving space's audience.
                for clearance in [session.clearance(), &display] {
                    if !commonfabric_core_exec::cfc::readable(&datum, clearance, &mut nested.labels)
                        .ok()?
                    {
                        return None;
                    }
                }
                let value = commonfabric_core_exec::across::transfer_observing(
                    &datum,
                    &nested.labels,
                    &mut labels,
                    &audience,
                )
                .ok()?;
                if waiting {
                    // A peer receives the reason without a label.
                    let known = labels.resolve(&value.label).ok()?;
                    return known
                        .confidentiality_equivalent(labels.resolve(&audience).ok()?)
                        .then_some(Err(Missing::Waiting));
                }
                Field::pack(&declaration.plan, &column.ty, &value, &labels)
                    .ok()
                    .map(Ok)
            })();
            match field.unwrap_or(Err(Missing::Unavailable)) {
                Ok(field) => {
                    fields.insert(name.clone(), field);
                }
                Err(reason) => {
                    missing.insert(name.clone(), reason);
                }
            }
        }
        Some((fields, nested.provider_expiry, levels))
    }

    /// The homes a wish in the instance or its children can read.
    fn homes(&self, installed: &InstancePlan) -> BTreeMap<SpaceId, Option<Weak<Snapshot>>> {
        let reads_home =
            !installed.plan.interface.requires.is_empty() || installed.plan.reads_home();
        [
            Some(self.peer.session.principal),
            self.peer.verified.read_home(),
        ]
        .into_iter()
        .flatten()
        .filter(|_| reads_home)
        .map(|person| {
            let home = self.live.application.homes.get(person.0);
            (person.0, home.as_ref().map(Arc::downgrade))
        })
        .collect()
    }
}

/// A name as a reader requires it.
pub(crate) fn export_name(name: &str) -> ExportName {
    ExportName {
        current: name.into(),
        former: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_later_expiry_is_waited_for() {
        let read_at = crate::lifecycle::now();
        let remaining = |expires| {
            let basis = Basis {
                heads: Default::default(),
                homes: Default::default(),
                expires,
                read_at,
                dependencies: Default::default(),
                busy: Default::default(),
            };
            basis.remaining()
        };
        assert_eq!(remaining(None), None);
        // Reading an expired result again returns the same one.
        assert_eq!(remaining(Some(read_at)), None);
        let wait = remaining(Some(read_at + 60_000)).unwrap();
        assert!(!wait.is_zero() && wait.as_millis() <= 60_000);
    }
}
