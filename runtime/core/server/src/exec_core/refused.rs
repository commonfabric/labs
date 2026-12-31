//! Pages refused at a limit that their viewers were told (READ-20), until the
//! browser is asked to subscribe again (CLIENT-25).

use super::*;
use crate::queue::Reopen;
use commonfabric_core_store::sequencer::RowKey;

/// The shortest and the longest time between two evaluations of a page that
/// reached a limit. The longest one lets a person see their page again soon
/// after its data fits.
pub(crate) const MIN_WAIT: Duration = Duration::from_secs(1);
const MAX_WAIT: Duration = Duration::from_secs(60);

/// The time between two evaluations, as a multiple of the time that the last
/// one took. One page thereby uses at most about 5% of its space's worker,
/// unless one evaluation takes longer than `MAX_WAIT` allows for.
const WAIT_FACTOR: u32 = 20;

/// A longer collection is not loaded for a refused page alone. A page can show
/// a few rows of such a collection without loading it.
pub(super) const MAX_LOADED_ROWS: usize = 10_000;

/// How many changed rows a commit holds at once for all refused pages.
const MAX_READ_ROWS: usize = 1_000;

/// The refusal that makes the client ask again after `wait`, rounded up so that
/// the client does not ask too soon.
pub(crate) fn busy(wait: Duration) -> Refusal {
    let ms = wait.as_nanos().div_ceil(1_000_000);
    Refusal::Busy {
        retry_after_ms: u32::try_from(ms).unwrap_or(u32::MAX),
    }
}

/// What a session subscribes to, whatever number it gives the subscription. A
/// smaller window is another page, since a client may ask for one at once.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Page {
    instance: Vec<u8>,
    view: u32,
    parameters: Vec<u8>,
    cursor: Vec<u8>,
    count: Option<u32>,
}

impl Page {
    pub(super) fn requested(request: &SubscribeMessage) -> Self {
        Self {
            instance: request.instance.clone(),
            view: request.view,
            parameters: request.parameters.clone(),
            cursor: request.window.cursor.clone(),
            count: Some(request.window.count),
        }
    }

    /// The page of an open view.
    pub(super) fn open(demand: &Demand) -> Self {
        let view = &demand.subscription;
        let cursor = view.window.after.map(|id| id.as_bytes().to_vec());
        Self {
            instance: view.instance.clone(),
            view: view.view.0,
            parameters: demand.parameters.clone(),
            cursor: cursor.unwrap_or_default(),
            count: view.window.count,
        }
    }
}

/// When the pages of each session that reached a limit may be evaluated again.
/// An `unsubscribe` leaves the time as it is, so that a client cannot ask
/// sooner with a new subscription.
#[derive(Default)]
pub(super) struct Waits(BTreeMap<(SessionId, Page), Instant>);

impl Waits {
    /// Records an evaluation that reached a limit at `now` and took `took`.
    pub(super) fn begin(&mut self, id: SessionId, page: Page, now: Instant, took: Duration) {
        self.0.retain(|_, until| *until > now);
        let wait = took.saturating_mul(WAIT_FACTOR).clamp(MIN_WAIT, MAX_WAIT);
        self.0.insert((id, page), now + wait);
    }

    /// The time for which the page may not be evaluated, if there is any left.
    pub(super) fn left(&self, id: SessionId, page: &Page, now: Instant) -> Option<Duration> {
        let until = self.0.get(&(id, page.clone()))?;
        let left = until.saturating_duration_since(now);
        (!left.is_zero()).then_some(left)
    }

    /// The time after which the client asks again. It is never shorter than
    /// `MIN_WAIT`, so that the client asks once for changes that come together.
    fn named(&self, id: SessionId, page: &Page, now: Instant) -> Duration {
        self.left(id, page, now).unwrap_or_default().max(MIN_WAIT)
    }

    /// Forgets a page that was evaluated within the limits.
    pub(super) fn end(&mut self, id: SessionId, page: Page) {
        self.0.remove(&(id, page));
    }

    pub(super) fn end_session(&mut self, id: SessionId) {
        self.0.retain(|(session, _), _| *session != id);
    }
}

/// A `subscribe` that was refused at a limit.
pub(super) struct RefusedView {
    pub actor: ActingSession,
    pub request_id: u32,
    pub page: Page,
    pub instance: [u8; 32],
    pub plan: PlanHash,
    join_responses: bool,
    /// The collections that the page reads.
    pub relations: BTreeSet<RelationId>,
}

impl BrowserBindings {
    /// Keeps a page refused at a limit, and loads the short collections that
    /// it reads. A commit cannot tell who could read a row that it removes from
    /// a collection that is not loaded.
    pub(super) fn keep_refused(
        &mut self,
        image: &mut MemoryImage,
        read: &CoreRead,
        actor: ActingSession,
        request: &SubscribeMessage,
    ) -> HostResult<()> {
        let store = read.sequencer.store();
        let row = self.resolve_root(store, &request.instance)?;
        let (instance, hash) = (*row.id.as_bytes(), row.plan);
        let asset = self.assets.root(hash).ok_or("Unknown instance")?;
        let plan = asset.installed.verified().executable();
        let time = policy_time(read.sequencer)?;
        let policy = self.policy(
            instance,
            plan,
            read.labels,
            actor,
            time,
            self.roots.limit(actor).as_ref(),
        )?;
        let subscription = subscription(request, row)?;
        let demand = Demand::new(
            &self.assets,
            plan,
            subscription,
            &policy,
            self.installations[&policy.instance]
                .selection
                .directory
                .is_some(),
            self.roots.sessions.get(&actor.id).is_some_and(|s| s.parts),
        )?;
        let inputs = demand.mounted.iter().map(|id| &plan.views[id].inputs);
        let inputs = inputs.flat_map(|inputs| inputs.iter().cloned());
        let mut relations = demand::collections(plan, inputs);
        // A page projected on the server still reads its bound singletons
        // even though the browser receives none of their rows.
        relations.extend(policy.inputs.values().map(|field| field.relation));
        demand::include_targets(plan, &mut relations);
        relations.retain(|id| plan.relations[id].scope != Scope::PerSession);
        let short = loadable(image, store, plan, &relations)?;
        let dependencies = &self.publication.dependencies;
        world::promote(dependencies, image, store, plan, short)?;
        let view = RefusedView {
            actor,
            request_id: request.request_id,
            page: Page::requested(request),
            instance,
            plan: hash,
            join_responses: demand.join_responses,
            relations,
        };
        self.refused.insert((actor.id, request.sub_id), view);
        Ok(())
    }

    /// Tells the client to subscribe again to an open view that reached a
    /// limit at `now`, in an evaluation that took `took`.
    pub(super) fn reopen_limited(
        &mut self,
        id: SessionId,
        limited: LimitedView,
        now: Instant,
    ) -> Reopen {
        let LimitedView {
            sub_id,
            request_id,
            page,
            took,
        } = limited;
        self.waits.begin(id, page.clone(), now, took);
        Reopen {
            session: id,
            sub_id,
            request_id,
            wait: self.waits.named(id, &page, now),
        }
    }

    pub(super) fn forget_refused(&mut self, id: SessionId, sub: u32) {
        self.refused.remove(&(id, sub));
    }

    /// The refused subscriptions of a session, in the order of their numbers.
    pub(super) fn refused_views(&self, id: SessionId) -> Vec<u32> {
        let session = self.refused.range((id, 0)..=(id, u32::MAX));
        session.map(|((_, sub), _)| *sub).collect()
    }

    /// Takes the refused pages that a commit can have made small enough. It
    /// names a page only for a changed row that its viewer may read completely,
    /// so the message tells nobody of a change that they may not see.
    pub(super) fn take_changed(
        &mut self,
        store: &Store,
        labels: &LabelStore,
        changed: &[RowKey],
        time: i64,
        now: Instant,
    ) -> Vec<Reopen> {
        let previous = self.previous.take();
        let mut refused = std::mem::take(&mut self.refused);
        refused.retain(|_, view| self.roots.can_read(view.actor));
        if refused.is_empty() {
            return vec![];
        }
        let read: BTreeSet<_> = refused
            .values()
            .filter_map(|view| Some((view, self.assets.root(view.plan)?)))
            .flat_map(|(view, asset)| {
                let plan = asset.installed.verified().executable();
                view.relations.iter().map(|&id| key(plan, id))
            })
            .collect();
        let current = self.root.as_ref();
        let loaded = |key| current.is_some_and(|root| root.relation(key).is_some());
        let mut ready = Vec::new();
        for changed in changed.chunks(MAX_READ_ROWS) {
            if refused.is_empty() {
                break;
            }
            let mut unloaded = changed
                .iter()
                .filter(|(key, _)| read.contains(key) && !loaded(*key))
                .peekable();
            let stored = if unloaded.peek().is_none() {
                Ok(BTreeMap::new())
            } else {
                store.read_accounted(|snapshot| {
                    let mut rows = BTreeMap::new();
                    for &(key, id) in unloaded {
                        if let Some(row) = snapshot.get(key, &id)? {
                            rows.insert((key, id), image::Row::from(row));
                        }
                    }
                    Ok(rows)
                })
            };
            // The commit is durable, so a failed read must not fail its delivery.
            let stored = stored.unwrap_or_else(|error| {
                report(None, None, "delivery", "refused pages", &error);
                BTreeMap::new()
            });
            let rows = |changed: &RowKey| {
                let (key, id) = *changed;
                let loaded = [previous.as_ref(), current].into_iter().flatten();
                let loaded = loaded.filter_map(move |root| {
                    let source = root.relation(key)?;
                    source.row(source.slot(&id)?)
                });
                loaded.chain(stored.get(changed).cloned())
            };
            ready.extend(
                refused
                    .extract_if(.., |_, view| {
                        self.shows_change(view, labels, rows, changed, time)
                            .unwrap_or(false)
                    })
                    .map(|((session, sub_id), view)| Reopen {
                        session,
                        sub_id,
                        request_id: view.request_id,
                        wait: self.waits.named(session, &view.page, now),
                    }),
            );
        }
        self.refused = refused;
        ready
    }

    /// Whether the viewer may read a changed row that the page reads. `rows`
    /// finds what the server knows of it before and after the commit.
    fn shows_change<I: Iterator<Item = image::Row>>(
        &self,
        view: &RefusedView,
        labels: &LabelStore,
        rows: impl Fn(&RowKey) -> I,
        changed: &[RowKey],
        time: i64,
    ) -> HostResult<bool> {
        let asset = self.assets.root(view.plan).ok_or("Unknown instance")?;
        let verified = asset.installed.verified();
        let plan = verified.executable();
        let relations = view.relations.iter().map(|&id| (key(plan, id), id));
        let relations: BTreeMap<_, _> = relations.collect();
        let mut changed = changed
            .iter()
            .filter_map(|row| Some((*relations.get(&row.0)?, row)))
            .peekable();
        if changed.peek().is_none() {
            return Ok(false);
        }
        let policy = self.policy(
            view.instance,
            plan,
            labels,
            view.actor,
            time,
            self.roots.limit(view.actor).as_ref(),
        )?;
        let session = browser(&self.connections, view.actor);
        let release = Release {
            plan: &verified,
            policy: &policy,
            session: &session,
        };
        let (viewer, display) = checked(policy.session(&session, 0, labels.dictionary()))?;
        let class = |id| portable_class(labels, id).ok();
        let mut admission = checked(release.admission([viewer.clearance(), &display], class))?;
        let mut reader = self.reader(view.actor.principal, view.instance);
        if view.join_responses {
            reader.answers = Some(AnswerReaders::for_page(
                view.instance,
                view.actor,
                &self.roots,
            ));
        }
        Ok(changed.any(|(relation, changed)| {
            rows(changed).any(|row| {
                reader.visible(plan, relation, &row)
                    && admission.admits(&confirmed_row(relation, row))
            })
        }))
    }
}

/// An open view that a commit brought to a limit.
pub(super) struct LimitedView {
    pub sub_id: u32,
    pub request_id: u32,
    pub page: Page,
    /// How long the evaluation took that reached the limit.
    pub took: Duration,
}

/// Those of `relations` whose rows, together with the rows that they can
/// reference, are loaded or can be loaded for a refused page.
fn loadable(
    image: &MemoryImage,
    store: &Store,
    plan: &ExecutablePlan,
    relations: &BTreeSet<RelationId>,
) -> HostResult<BTreeSet<RelationId>> {
    let long = store.read_accounted(|snapshot| {
        let mut long = BTreeSet::new();
        for &id in relations {
            let key = key(plan, id);
            if image.sequenced().relation(key).is_none()
                && snapshot.longer_than(key, MAX_LOADED_ROWS)?
            {
                long.insert(id);
            }
        }
        Ok(long)
    })?;
    let mut short = relations.clone();
    short.retain(|&id| {
        let mut needed = BTreeSet::from([id]);
        demand::include_targets(plan, &mut needed);
        needed.is_disjoint(&long)
    });
    Ok(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(count: u32) -> Page {
        Page {
            instance: vec![1; 32],
            view: 7,
            parameters: vec![],
            cursor: vec![],
            count: Some(count),
        }
    }

    /// A reply can bring back a refused page only for the reader who
    /// asked. A matching partition alone cannot identify that reader.
    #[test]
    fn a_refused_page_can_see_its_own_private_answer() -> HostResult<()> {
        use crate::exec_core::tests::{compile, prepared_view};

        let compiled = compile(
            r#"
import {generateText, pattern, type Default, type PatternState, UI} from "@commonfabric/pattern-language";
interface State { note: Default<string, "note"> }
export const Page = pattern((s: PatternState<State>) => {
  const answer = generateText({prompt: s.note});
  return {[UI]: <p>{answer.result ?? "waiting"}</p>};
});
"#,
        );
        let plan = decode_executable(&compiled.plan_bytes)?;
        let view = compiled.updated_lock.views.active["entry#Page.[UI]"];
        let relation = window::response_relations(&plan, ViewId(view))
            .next()
            .unwrap();
        let dir = tempfile::tempdir()?;
        let (mut core, mut store, mut labels, actor, request) =
            prepared_view(dir.path(), &plan, view);
        let sequencer = Sequencer::open(&mut store, Default::default())?;
        let read = CoreRead {
            worlds: &mut Worlds::default(),
            sequencer: &sequencer,
            labels: &mut labels,
        };
        let bindings = &mut core.bindings;
        bindings.keep_refused(core.image.as_mut().unwrap(), &read, actor, &request)?;
        let kept = &bindings.refused[&(actor.id, request.sub_id)];
        let id = [7; 32];
        let changed = [(key(&plan, relation), id)];
        let time = policy_time(&sequencer)?;
        let shows = |owner, issuer| {
            let mut row = empty(id, owner, partition(actor.principal), &[]);
            row.issuer = Some(issuer);
            let rows = |_: &RowKey| std::iter::once(image::Row::from(row.clone()));
            bindings.shows_change(kept, &labels, rows, &changed, time)
        };
        assert!(!shows(kept.instance, [2; 32])?);
        assert!(!shows([3; 32], actor.principal.0)?);
        assert!(shows(kept.instance, actor.principal.0)?);
        Ok(())
    }

    /// The wait grows with the time that an evaluation took, between two bounds.
    #[test]
    fn a_page_waits_twenty_times_as_long_as_its_evaluation_took() {
        let (id, now) = (SessionId(1), Instant::now());
        for (took, wait) in [
            (0, 1_000),
            (50, 1_000),
            (51, 1_020),
            (400, 8_000),
            (3_000, 60_000),
            (12_000, 60_000),
        ] {
            let mut waits = Waits::default();
            waits.begin(id, page(5), now, Duration::from_millis(took));
            let named = waits.named(id, &page(5), now);
            assert_eq!(named, Duration::from_millis(wait), "{took}");
            assert_eq!(waits.left(id, &page(5), now), Some(named));
            assert_eq!(waits.left(id, &page(5), now + named), None);
        }
    }

    /// The time runs from the last evaluation, so a page that has waited for
    /// long is named only the shortest time.
    #[test]
    fn a_wait_runs_from_the_last_evaluation() {
        let (id, start) = (SessionId(1), Instant::now());
        let after = |ms| start + Duration::from_millis(ms);
        let mut waits = Waits::default();
        waits.begin(id, page(5), start, Duration::from_millis(400));
        for (ms, left, named) in [
            (3_000, 5_000, 5_000),
            (7_500, 500, 1_000),
            (90_000, 0, 1_000),
        ] {
            let time = waits.left(id, &page(5), after(ms)).unwrap_or_default();
            assert_eq!(time, Duration::from_millis(left));
            let time = waits.named(id, &page(5), after(ms));
            assert_eq!(time, Duration::from_millis(named));
        }
    }

    /// Only the page itself waits, and only for the session that asked for it.
    #[test]
    fn a_wait_holds_one_page_of_one_session() {
        let (id, other, now) = (SessionId(1), SessionId(2), Instant::now());
        let held = |waits: &Waits, id, count| waits.left(id, &page(count), now).is_some();
        let mut waits = Waits::default();
        waits.begin(id, page(5), now, Duration::ZERO);
        waits.begin(id, page(6), now, Duration::ZERO);
        waits.begin(other, page(5), now, Duration::ZERO);
        // A client that is refused a window can ask for a smaller one at once.
        assert!(!held(&waits, id, 2));
        waits.end(id, page(5));
        assert!(!held(&waits, id, 5) && held(&waits, id, 6) && held(&waits, other, 5));
        waits.end_session(id);
        assert!(!held(&waits, id, 6) && held(&waits, other, 5));

        // Waits that are over take no memory once another one begins.
        let later = now + MIN_WAIT;
        waits.begin(id, page(6), later, Duration::ZERO);
        assert_eq!(waits.0.len(), 1);
    }

    #[test]
    fn a_wait_is_rounded_up_to_milliseconds() {
        let wait = busy(Duration::from_micros(1_001));
        assert_eq!(wait, Refusal::Busy { retry_after_ms: 2 });
    }
}
