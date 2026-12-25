//! Maintains projected text keys in the same write transaction as the base rows.

use super::*;
use crate::plans::verified::intact;
use commonfabric_core_exec::{
    InstalledPlan,
    eval::postings::{Document as Projected, Site},
    space_instance::following::executable_bytes,
};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error, Writer},
    search::{
        DIRECTORY_BASE, Document, Layout, RowKey,
        build::{Coverage, Numbered},
    },
    sequencer::{BatchView, DeriveHook, DerivedBatch, DerivedRows},
};
use std::{borrow::Cow, sync::Arc};

/// An index over at most this many rows is built before the first commit. That
/// takes about as long as a commit.
const AT_ONCE: usize = 1000;

/// A search reads a list of at most this many rows while its index is built.
/// A longer list has no answer until then.
pub(crate) const READ_WITHOUT: usize = 10_000;

pub type Sites = BTreeMap<LineageId, BTreeMap<QueryId, Site>>;

/// The checked plans whose functions project the rows that a write changes.
/// A commit can come from an event, a response, a merge or a rule, so the
/// index loads a plan that it does not hold.
#[derive(Default)]
pub(crate) struct Checked {
    plans: BTreeMap<PlanHash, Arc<InstalledPlan>>,
    /// Versions of a pattern that stopped each other's index builds.
    contested: BTreeSet<PlanHash>,
}

impl Checked {
    /// Plans whose events alternate keep their place.
    const HELD: usize = 8;

    fn plan(&mut self, store: &mut Store, hash: PlanHash) -> binding::Result<Arc<InstalledPlan>> {
        if let Some(plan) = self.plans.get(&hash) {
            return Ok(plan.clone());
        }
        let plan = Arc::new(store.read(|s| checked_plan(s, hash))?);
        if self.plans.len() == Self::HELD {
            self.plans.clear();
        }
        self.plans.insert(hash, plan.clone());
        Ok(plan)
    }
}

/// Checks the cached handles against the publication visible to this read.
/// A missing query in the returned map uses the evaluator's scan path.
pub(super) fn ready_sites<'a>(
    snapshot: &binding::Snapshot,
    lineage: LineageId,
    hash: PlanHash,
    sites: &'a BTreeMap<QueryId, Site>,
) -> binding::Result<Cow<'a, BTreeMap<QueryId, Site>>> {
    let mut ready = Cow::Borrowed(sites);
    for (&id, site) in sites {
        let published =
            snapshot.text_site(&Layout::Root.definition(lineage, hash, id))? == Some(site.index.id);
        if !published && !snapshot.text_site_retired(site.index.id)? {
            ready.to_mut().remove(&id);
        } else if site.scan_only == published {
            ready.to_mut().get_mut(&id).unwrap().scan_only = !published;
        }
    }
    Ok(ready)
}

impl ExecSpaceCore {
    /// Directory indexes partition each stored relation by instance owner.
    pub(crate) fn directory_site(
        snapshot: &binding::Snapshot,
        plan: &ExecutablePlan,
        hash: PlanHash,
        query: QueryId,
    ) -> binding::Result<Option<Site>> {
        let Some(mut site) = Site::new(plan, &plan.queries[&query], 0) else {
            return Ok(None);
        };
        let bytes = Layout::Directory.definition(plan.header.lineage, hash, query);
        if let Some(ordinal) = snapshot.text_site(&bytes)? {
            site.index.id = ordinal;
        } else if let Some(ordinal) = snapshot.retired_directory_text_site(&bytes)? {
            site.index.id = ordinal;
            site.scan_only = true;
        } else {
            return Ok(None);
        }
        Ok(Some(site))
    }

    /// The searches of `plan` whose index is being built, by the list that
    /// they search. Over a list of more than [`READ_WITHOUT`] rows, they wait.
    pub(crate) fn searches_in_build(
        store: &Store,
        plan: &ExecutablePlan,
        hash: PlanHash,
    ) -> BTreeMap<RelationId, Vec<QueryId>> {
        let mut searches = BTreeMap::<_, Vec<_>>::new();
        for build in store.text_builds() {
            let query = plan.queries.keys().find(|&&id| {
                *Layout::Directory.definition(plan.header.lineage, hash, id) == *build.definition
            });
            if let Some(&id) = query {
                searches
                    .entry(build.relation.relation)
                    .or_default()
                    .push(id);
            }
        }
        searches
    }

    /// Whether a search of `plan` over a long list of this instance has no
    /// index, and none is being built. Such a search reads all rows.
    pub(crate) fn lacks_text_index(
        snapshot: &binding::Snapshot,
        plan: &ExecutablePlan,
        hash: PlanHash,
        instance: &[u8; 32],
    ) -> binding::Result<bool> {
        let relations = snapshot.relations();
        for (&id, query) in &plan.queries {
            if let Some(site) = Site::new(plan, query, 0)
                && relations.contains(&key(plan, site.relation))
                && Self::directory_site(snapshot, plan, hash, id)?.is_none()
                && snapshot.list_exceeds(key(plan, site.relation), instance, READ_WITHOUT)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a page of this pattern can show the result of a search.
    pub(crate) fn searches(plan: &ExecutablePlan) -> bool {
        !plan.sub_plans.is_empty()
            || plan
                .queries
                .values()
                .any(|query| Site::new(plan, query, 0).is_some())
    }

    /// Builds the missing indexes of a stored plan now. The space serves
    /// nothing else until they are ready.
    pub(crate) fn finish_text_builds(
        store: &mut Store,
        hash: PlanHash,
        checked: &mut Checked,
    ) -> binding::Result<()> {
        let plan = checked.plan(store, hash)?;
        Self::ensure_directory_text(store, plan.verified().executable(), hash, checked)?;
        Self::run_text_builds(store, hash, checked)
    }

    /// Takes the turns of a plan's builds one after the other until they end.
    fn run_text_builds(
        store: &mut Store,
        hash: PlanHash,
        checked: &mut Checked,
    ) -> binding::Result<()> {
        while store.text_builds().any(|build| build.serves(hash)) {
            if store.text_build_turn() {
                Self::advance_text_build(store, checked)?;
            } else {
                store.maintain_text_indexes()?;
            }
        }
        Ok(())
    }

    /// Starts to build the missing indexes of a stored plan.
    pub(crate) fn start_text_builds(
        store: &mut Store,
        hash: PlanHash,
        checked: &mut Checked,
    ) -> binding::Result<()> {
        let plan = checked.plan(store, hash)?;
        Self::ensure_directory_text(store, plan.verified().executable(), hash, checked)?;
        Ok(())
    }

    /// Installs missing sites before admitting a directory write. A new
    /// site over a large list is built between the commits that follow.
    pub(crate) fn directory_text(
        store: &mut Store,
        plan: Option<&ExecutablePlan>,
        hash: PlanHash,
        checked: &mut Checked,
        overlay: &EventOverlay,
    ) -> binding::Result<DirectoryText> {
        if overlay.upserts.is_empty() && overlay.deletes.is_empty() {
            return Ok(DirectoryText::default());
        }
        let plan = plan.ok_or(Error::Format("Missing application plan"))?;
        let lineage = plan.header.lineage;
        if overlay.upserts.iter().any(|(k, _)| k.lineage != lineage)
            || overlay.deletes.iter().any(|(k, _)| k.lineage != lineage)
        {
            return Err(Error::Format(
                "Application write outside the installed lineage",
            ));
        }
        Self::ensure_directory_text(store, plan, hash, checked)
    }

    /// A pattern upgrade can add an index to a populated relation without
    /// an intervening event. Finish the build and retire superseded sites
    /// before the first subscription or write.
    pub(crate) fn ensure_directory_text(
        store: &mut Store,
        plan: &ExecutablePlan,
        hash: PlanHash,
        checked: &mut Checked,
    ) -> binding::Result<DirectoryText> {
        let lineage = plan.header.lineage;
        // Only one version of a pattern has its indexes, so two versions that
        // are both in use could stop each other's builds for ever. Once that
        // has happened, each of the two finishes its own at once.
        let others: Vec<_> = store
            .text_builds()
            .filter(|build| build.relation.lineage == lineage && !build.serves(hash))
            .filter_map(|build| build.definition.get(32..)?.first_chunk())
            .map(|&plan| PlanHash(plan))
            .collect();
        if !others.is_empty() {
            checked.contested.insert(hash);
            checked.contested.extend(others);
        }
        let contested = checked.contested.contains(&hash);
        let mut batch = DirectoryText::default();
        let sites = plan
            .queries
            .iter()
            .filter_map(|(&id, query)| Some((id, Site::new(plan, query, 0)?)));
        let (mut published, relations) =
            store.read(|s| Ok((s.published_text_sites(&lineage.0)?, s.relations())))?;
        let mut installed = BTreeSet::new();
        for (id, mut site) in sites {
            let relation = key(plan, site.relation);
            if !relations.contains(&relation) {
                continue;
            }
            if site.runs_functions() {
                site = site.with_plan(Some(&checked.plan(store, hash)?));
            }
            // An exported verb can write through the directory while an
            // installed root reads the unpartitioned index. Maintain both
            // layouts only when their exact executable and format agree.
            if let Some(ordinal) = published.remove(&Layout::Root.definition(lineage, hash, id)) {
                let mut root = site.clone();
                root.index.id = ordinal;
                installed.insert(ordinal);
                batch.roots.entry(lineage).or_default().insert(id, root);
            }
            let bytes = Layout::Directory.definition(lineage, hash, id);
            if let Some(ordinal) = published.remove(&bytes) {
                site.index.id = ordinal;
            } else if let Some(ordinal) = store.read(|s| s.retired_directory_text_site(&bytes))? {
                site.index.id = ordinal;
                site.scan_only = true;
            } else if Self::takes_turns(store, relation, &mut site, &bytes)? {
                store.build_text_index(site.index, &bytes, relation)?;
            } else {
                // A single document can exceed the WAL budget. Reads scan
                // until all batches and the publication have committed.
                match build_directory_site(store, relation, &mut site, &bytes) {
                    Err(Error::WalBudgetExceeded) => continue,
                    Err(Error::TextIndexRetired) => site.scan_only = true,
                    result => result?,
                }
            }
            // Maintenance during another site's backfill can retire an
            // ordinal that was published at the start of installation.
            installed.insert(site.index.id);
            batch.sites.entry(lineage).or_default().insert(id, site);
        }
        batch.retire = published.into_values().collect();
        // Retirement can span several WAL batches. The maintenance turns
        // erase what a large index leaves.
        let unfinished = store.read(|s| s.unfinished_directory_text_sites(&lineage.0))?;
        let large = store.read(|s| s.text_numbers_exceed(AT_ONCE))?;
        for &id in batch.retire.iter().chain(&unfinished) {
            if installed.contains(&id) {
                continue;
            }
            store.stop_text_build(id)?;
            if large {
                store.reset_text_site(id)?;
            } else {
                store.clear_text_site(id)?;
            }
        }
        if contested && store.text_builds().any(|build| build.serves(hash)) {
            Self::run_text_builds(store, hash, checked)?;
            return Self::ensure_directory_text(store, plan, hash, checked);
        }
        Ok(batch)
    }

    /// Whether the index of this search is built in turns: its list is large,
    /// or an earlier build left storage that takes long to erase.
    fn takes_turns(
        store: &mut Store,
        relation: RelationKey,
        site: &mut Site,
        definition: &[u8],
    ) -> binding::Result<bool> {
        if let Some(build) = store.text_builds().find(|b| *b.definition == *definition) {
            site.index = build.index;
            return Ok(true);
        }
        site.index.id = store.write(|w| w.directory_text_ordinal(definition))?;
        store.read(|s| {
            Ok(s.relation_exceeds(relation, AT_ONCE)?
                || s.text_site_reset(site.index.id)?.is_some() && s.text_numbers_exceed(AT_ONCE)?)
        })
    }

    /// Takes a step of an index that is being built, and returns whether that
    /// was the last one.
    pub(crate) fn advance_text_build(
        store: &mut Store,
        checked: &mut Checked,
    ) -> binding::Result<bool> {
        let Some(build) = store.next_text_build() else {
            return Ok(false);
        };
        let hash = build
            .definition
            .get(32..)
            .and_then(|site| site.first_chunk())
            .map(|&hash| PlanHash(hash))
            .ok_or(Error::Format("Invalid text index definition"))?;
        let checked = checked.plan(store, hash)?;
        let plan = checked.verified().executable();
        let site = plan
            .queries
            .iter()
            .find(|&(&id, _)| {
                *Layout::Directory.definition(plan.header.lineage, hash, id) == *build.definition
            })
            .and_then(|(_, query)| Site::new(plan, query, build.index.id))
            .ok_or(Error::Format("Missing text search"))?
            .with_plan(Some(&checked));
        store.advance_text_build(build, |w, row| add(w, &site, row))
    }
}

#[derive(Default)]
pub(crate) struct DirectoryText {
    roots: Sites,
    sites: Sites,
    retire: Vec<u32>,
}

impl DirectoryText {
    /// A refused second invocation can leave the setter as the only edit.
    pub(crate) fn include_setter(
        &mut self,
        store: &mut Store,
        plan: Option<&ExecutablePlan>,
        hash: PlanHash,
        checked: &mut Checked,
        edit: &EventOverlay,
    ) -> binding::Result<()> {
        if !plan.is_some_and(|p| self.sites.contains_key(&p.header.lineage)) {
            let setter = ExecSpaceCore::directory_text(store, plan, hash, checked, edit)?;
            self.sites.extend(setter.sites);
            self.roots.extend(setter.roots);
        }
        Ok(())
    }

    pub(crate) fn prepare(&self) -> impl DeriveHook {
        Prepare(vec![self.sites.clone(), self.roots.clone()], Vec::new())
    }
}

fn build_directory_site(
    store: &mut Store,
    relation: RelationKey,
    site: &mut Site,
    definition: &[u8],
) -> binding::Result<()> {
    site.index.id = store.write(|w| w.directory_text_ordinal(definition))?;
    if !prepare(store, site, definition)? {
        return Ok(());
    }
    backfill(store, relation, site, definition)
}

fn backfill(
    store: &mut Store,
    relation: RelationKey,
    site: &Site,
    definition: &[u8],
) -> binding::Result<()> {
    let result = fill(store, relation, site, definition);
    if matches!(result, Err(Error::WalBudgetExceeded)) {
        store.clear_text_site(site.index.id)?;
    }
    result
}

fn fill(
    store: &mut Store,
    relation: RelationKey,
    site: &Site,
    definition: &[u8],
) -> binding::Result<()> {
    let (mut numbered, mut rows) = (Vec::new(), 4096);
    loop {
        // Identifiers are in no order, so between the numbers of a long list
        // nearly each of them can change a page of its own.
        match store.write(|w| w.number_text_rows(relation, &numbered, None, site.index, rows)) {
            Err(Error::WalBudgetExceeded) if rows > 1 => rows /= 2,
            last => match last? {
                Numbered::Through(last) => numbered = last,
                Numbered::Done | Numbered::Short => break,
            },
        }
    }
    let mut reader = store.reader()?;
    let mut batches = Batches::default();
    let range = reader.read(|s| s.text_number_range(relation))?;
    let (mut through, end) = range.map_or((0, 0), |(first, end)| (first - 1, end));
    while let Some((last, rows)) = reader.read(|s| s.text_backfill(relation, through, end, 1024))? {
        through = last;
        batches.write(store, &rows, |w, row| add(w, site, row))?;
    }
    store.write(|w| w.publish_text_site(site.index, definition))
}

/// A search of an installed root, with the number of the index it holds.
struct RootSearch<'a> {
    hash: PlanHash,
    plan: &'a ExecutablePlan,
    query: QueryId,
    site: Site,
    definition: Vec<u8>,
    number: Option<u32>,
    known: bool,
}

pub(super) fn install(
    store: &mut Store,
    assets: &PlanAssets,
    sites: &mut Sites,
    demand: Option<(PlanHash, &BTreeSet<QueryId>)>,
) -> HostResult<()> {
    if demand.is_none() {
        sites.clear();
    }
    let mut searches = Vec::new();
    let mut numbers = BTreeSet::new();
    for (&hash, asset) in assets.roots() {
        let plan = asset.installed.verified().executable();
        let lineage = plan.header.lineage;
        if let Some(known) = sites.get_mut(&lineage)
            && let Cow::Owned(ready) = store.read(|s| ready_sites(s, lineage, hash, known))?
        {
            *known = ready;
        }
        for (&id, query) in &plan.queries {
            let Some(site) = Site::new(plan, query, 0) else {
                continue;
            };
            let site = site.with_plan(Some(&asset.installed));
            let definition = Layout::Root.definition(lineage, hash, id);
            let known = sites.get(&lineage).and_then(|known| known.get(&id));
            let number = match known {
                Some(known) => Some(known.index.id),
                None => store.read(|s| s.text_site(&definition))?,
            };
            numbers.extend(number);
            searches.push(RootSearch {
                hash,
                plan,
                query: id,
                site,
                definition,
                number,
                known: known.is_some(),
            });
        }
    }
    // An upgrade can keep an index and still change the order of the
    // searches. A search keeps the number of the index it holds, and the
    // others take the lowest numbers left, in order.
    let held = numbers.clone();
    let mut free = (0..DIRECTORY_BASE).filter(|number| !held.contains(number));
    for search in searches {
        let RootSearch {
            hash,
            plan,
            query: id,
            mut site,
            definition,
            number,
            known,
        } = search;
        site.index.id = match number {
            Some(number) => number,
            None => free.next().ok_or("Too many search sites")?,
        };
        numbers.insert(site.index.id);
        if known || demand.is_some_and(|(h, queries)| hash != h || !queries.contains(&id)) {
            continue;
        }
        let lineage = plan.header.lineage;
        if store.read(|s| s.text_site_retired(site.index.id))? {
            site.scan_only = true;
            sites.entry(lineage).or_default().insert(id, site);
            continue;
        }
        let relation = key(plan, site.relation);
        // A single oversized projection can exceed even an indivisible
        // batch. Keep the scan evaluator until the index can be published.
        let rebuild = match prepare(store, &site, &definition) {
            Err(Error::TextIndexRetired) => {
                site.scan_only = true;
                false
            }
            Err(Error::WalBudgetExceeded) => continue,
            result => result?,
        };
        if rebuild {
            // Publish an empty site before the first event so every insert
            // gets its SEARCH-46 number in the base row transaction.
            if demand.is_none() && !store.read(|s| s.relation_is_empty(relation))? {
                continue;
            }
            match backfill(store, relation, &site, &definition) {
                Err(Error::WalBudgetExceeded) => continue,
                Err(Error::TextIndexRetired) => site.scan_only = true,
                result => result?,
            }
        }
        sites
            .entry(plan.header.lineage)
            .or_default()
            .insert(id, site);
    }
    if demand.is_none() {
        store.clear_removed_root_sites(&numbers)?;
    }
    Ok(())
}

/// An unpublished site may contain postings for any previous version of
/// its rows. Always start its backfill from an empty index.
fn prepare(store: &mut Store, site: &Site, definition: &[u8]) -> binding::Result<bool> {
    if store.read(|s| s.text_site(definition))? == Some(site.index.id) {
        return Ok(false);
    }
    // Resume even if the remaining postings would now fit a fast reset.
    // The bounded purge also finishes reconciling orphaned row numbers.
    if store.read(|s| s.text_site_reset_pending(site.index.id))? {
        store.clear_text_site(site.index.id)?;
    }
    let prepare = |w: &Writer| w.prepare_text_site(site.index, definition);
    match store.write(prepare) {
        Err(Error::WalBudgetExceeded) => {
            // The fast reset rolled back. Even a ready index belongs to an
            // old definition when its ordinal is reused (SEARCH-18).
            store.clear_text_site(site.index.id)?;
            store.write(prepare)
        }
        result => result,
    }
}

/// The number of rows that one transaction of a build can take. A row costs
/// more pages the larger the index is, and variable term lengths mean that even
/// a few rows can span hundreds of pages. A batch that the WAL guard stopped has
/// done its work for nothing, so the next ones keep the size that fitted.
struct Batches {
    rows: usize,
    /// The batches that were written since the size last changed.
    written: u32,
}

impl Default for Batches {
    fn default() -> Self {
        Self {
            rows: 1024,
            written: 0,
        }
    }
}

impl Batches {
    /// Rows with less text can follow, so twice the size gets a trial after
    /// this many batches.
    const TRIAL: u32 = 16;

    fn write<T>(
        &mut self,
        store: &mut Store,
        mut rows: &[T],
        apply: impl Fn(&Writer, &T) -> binding::Result<()>,
    ) -> binding::Result<()> {
        while !rows.is_empty() {
            let (now, later) = rows.split_at(rows.len().min(self.rows));
            match store.write(|w| now.iter().try_for_each(|row| apply(w, row))) {
                Err(Error::WalBudgetExceeded) if now.len() > 1 => {
                    self.rows = now.len() / 2;
                    self.written = 0;
                    continue;
                }
                result => result?,
            }
            rows = later;
            self.written += 1;
            if self.written == Self::TRIAL {
                self.rows = (self.rows * 2).min(1024);
                self.written = 0;
            }
        }
        Ok(())
    }
}

/// Writes the change of a row that a commit makes.
fn change(
    writer: &Writer,
    site: &Site,
    old: Option<&Row>,
    new: Option<&Row>,
) -> binding::Result<()> {
    writer.visit_text_site(site.index);
    let old = old.filter(|row| owned(site, row));
    let new = new.filter(|row| owned(site, row));
    let Some(row) = old.or(new) else {
        return Ok(());
    };
    if let (Some(a), Some(b)) = (old, new)
        && a.occurrence == b.occurrence
        && a.owner == b.owner
        && a.partition == b.partition
        && a.labels.existence == b.labels.existence
        && site.unchanged(a, b)
    {
        return Ok(());
    }
    let key = RowKey {
        relation: site.relation.0,
        id: row.id.to_vec(),
    };
    // A row that stays has its number, or waits for the build to number it.
    let renumber = || match (old, new) {
        (Some(_), Some(_)) => Ok(()),
        _ => writer.change_text_number(&key, new.is_some()),
    };
    if writer.text_site_retired(site.index.id)? {
        return renumber();
    }
    if writer.text_coverage(site.index, &key, old.is_none())? == Coverage::Build {
        return if new.is_none() { renumber() } else { Ok(()) };
    }
    write_entries(writer, site, &key, old, new)?;
    // A removal from an index that is being built leaves the number.
    if new.is_none() { renumber() } else { Ok(()) }
}

fn owned(site: &Site, row: &Row) -> bool {
    site.index.id < DIRECTORY_BASE || row.partition == 0
}

/// Writes the entries of a row that a build reads.
fn add(writer: &Writer, site: &Site, row: &Row) -> binding::Result<()> {
    if !owned(site, row) {
        return Ok(());
    }
    if writer.text_site_retired(site.index.id)? {
        return Err(Error::TextIndexRetired);
    }
    let key = RowKey {
        relation: site.relation.0,
        id: row.id.to_vec(),
    };
    write_entries(writer, site, &key, None, Some(row))
}

fn write_entries(
    writer: &Writer,
    site: &Site,
    key: &RowKey,
    old: Option<&Row>,
    new: Option<&Row>,
) -> binding::Result<()> {
    let project = |row: &Row| {
        let owner: &[u8] = if site.index.id >= DIRECTORY_BASE {
            &row.owner
        } else {
            &[]
        };
        let projected = site.document(owner, row)?;
        let contribution = writer.text_class(site.index, &projected.contribution)?;
        let tested = projected.tested.iter().map(|(key, classes)| {
            let class = writer.text_class(site.index, classes)?;
            Ok((key.clone(), class))
        });
        let tested = tested.collect::<binding::Result<Vec<_>>>()?;
        Ok::<_, Error>((projected, contribution, tested))
    };
    let before = old.map(project).transpose()?;
    let after = new.map(project).transpose()?;
    let old = old.zip(before.as_ref());
    let new = new.zip(after.as_ref());
    let old = old.map(|old| document(key, old)).transpose()?;
    let new = new.map(|new| document(key, new)).transpose()?;
    writer.change_text_index(site.index, old.as_ref(), new.as_ref())
}

/// A projected row, the class of its part and the classes of its tests.
type Entry = (Projected, LabelClassId, Vec<(Vec<u8>, LabelClassId)>);

fn document<'a>(
    key: &'a RowKey,
    (row, (projected, contribution, tested)): (&Row, &'a Entry),
) -> binding::Result<Document<'a>> {
    let position = row
        .occurrence
        .as_deref()
        .map(|b| {
            b.try_into()
                .map(u64::from_be_bytes)
                .map_err(|_| Error::Format("Invalid search row position"))
        })
        .transpose()?
        .unwrap_or(u64::MAX);
    Ok(Document {
        key,
        fields: &projected.fields,
        position,
        existence: row.labels.existence,
        contribution: *contribution,
        equality: &projected.equality,
        tested,
    })
}

type Change = (Site, Option<Row>, Option<Row>);

/// A root handler and an exported directory verb can edit the same
/// collection. Maintain the matching directory layout in the same commit.
/// `roots` can lack a published root site. Its index is maintained as well,
/// because a commit with this hook does not unpublish what it leaves out.
pub(super) fn root_writes(
    store: &Store,
    assets: &PlanAssets,
    mut roots: Sites,
) -> binding::Result<Prepare> {
    let mut directory = Sites::new();
    for (hash, asset) in assets.roots() {
        let plan = asset.installed.verified().executable();
        let lineage = plan.header.lineage;
        let mut queries = plan
            .queries
            .iter()
            .filter_map(|(&id, query)| Site::new(plan, query, 0).map(|_| id))
            .peekable();
        if queries.peek().is_none() {
            continue;
        }
        store.read(|snapshot| {
            let building = snapshot.building_text_sites(&lineage.0)?;
            for id in queries {
                let root = Layout::Root.definition(lineage, *hash, id);
                if let Some(ordinal) = snapshot.text_site(&root)? {
                    let known = roots.entry(lineage).or_default();
                    if known.get(&id).is_none_or(|site| site.index.id != ordinal)
                        && let Some(site) = Site::new(plan, &plan.queries[&id], ordinal)
                    {
                        known.insert(id, site.with_plan(Some(&asset.installed)));
                    }
                }
                let definition = Layout::Directory.definition(lineage, *hash, id);
                let mut site = ExecSpaceCore::directory_site(snapshot, plan, *hash, id)?;
                if site.is_none()
                    && let Some(&ordinal) = building.get(&definition)
                {
                    site = Site::new(plan, &plan.queries[&id], ordinal);
                }
                if let Some(site) = site {
                    let site = site.with_plan(Some(&asset.installed));
                    directory.entry(lineage).or_default().insert(id, site);
                }
            }
            Ok(())
        })?;
    }
    Ok(Prepare(vec![roots, directory], Vec::new()))
}

/// Finds a lineage's published and unfinished sites over `relations`, whichever executable
/// and layout each one serves.
fn published_sites(
    snapshot: &binding::Snapshot,
    lineage: LineageId,
    relations: &BTreeSet<RelationId>,
) -> binding::Result<Vec<Sites>> {
    let mut published = snapshot.published_text_sites(&lineage.0)?;
    published.extend(snapshot.building_text_sites(&lineage.0)?);
    let hashes: BTreeSet<_> = published
        .keys()
        .filter_map(|definition| definition.get(32..)?.first_chunk())
        .map(|&hash| PlanHash(hash))
        .collect();
    let mut sites = Vec::new();
    for hash in hashes {
        let (_, plan) = stored_plan(snapshot, hash)?;
        let mut checked = None;
        let mut layouts = [Sites::new(), Sites::new()];
        for (&id, query) in &plan.queries {
            let definitions = [
                Layout::Root.definition(lineage, hash, id),
                Layout::Directory.definition(lineage, hash, id),
            ];
            for (layout, definition) in layouts.iter_mut().zip(definitions) {
                if let Some(&ordinal) = published.get(&definition)
                    && let Some(mut site) = Site::new(&plan, query, ordinal)
                    && relations.contains(&site.relation)
                {
                    if site.runs_functions() {
                        if checked.is_none() {
                            checked = Some(Arc::new(checked_plan(snapshot, hash)?));
                        }
                        site = site.with_plan(checked.as_ref());
                    }
                    layout.entry(lineage).or_default().insert(id, site);
                }
            }
        }
        sites.extend(layouts);
    }
    Ok(sites)
}

/// The error for an intact plan that this build cannot decode or refuses.
const INVALID_PLAN: &str = "Invalid application plan";

fn stored_plan(
    snapshot: &binding::Snapshot,
    hash: PlanHash,
) -> binding::Result<(Vec<u8>, ExecutablePlan)> {
    let bytes =
        executable_bytes(snapshot, hash)?.ok_or(Error::Format("Missing application plan"))?;
    if !intact(hash, &bytes) {
        return Err(Error::Format("Application plan does not match its hash"));
    }
    let plan = decode_executable(&bytes).map_err(|_| Error::Format(INVALID_PLAN))?;
    Ok((bytes, plan))
}

/// Verifies a stored plan with the plans that it mounts.
fn checked_plan(snapshot: &binding::Snapshot, hash: PlanHash) -> binding::Result<InstalledPlan> {
    check_with_parts(hash, |hash| stored_plan(snapshot, hash))
}

/// Verifies the plan `root` after the plans that it mounts. Each plan is loaded
/// and verified once, however many places mount it.
fn check_with_parts(
    root: PlanHash,
    mut load: impl FnMut(PlanHash) -> binding::Result<(Vec<u8>, ExecutablePlan)>,
) -> binding::Result<InstalledPlan> {
    let mut checked = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut work = vec![(root, None)];
    while let Some((hash, loaded)) = work.pop() {
        let Some((bytes, parts)) = loaded else {
            if !seen.insert(hash) {
                continue;
            }
            let (bytes, plan) = load(hash)?;
            let parts: BTreeSet<_> = plan
                .sub_plans
                .values()
                .filter_map(|sub| match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect();
            work.push((hash, Some((bytes, parts.clone()))));
            work.extend(parts.into_iter().map(|part| (part, None)));
            continue;
        };
        let imports: Vec<_> = parts.iter().filter_map(|part| checked.get(part)).collect();
        let plan = InstalledPlan::install_with_imports(&bytes, hash, &imports)
            .map_err(|_| Error::Format(INVALID_PLAN))?;
        checked.insert(hash, plan);
    }
    Ok(checked.remove(&root).expect("the root is verified last"))
}

/// Maintains the published sites of every lineage whose rows a batch
/// changes, for a batch that no single plan produced.
#[derive(Default)]
pub(crate) struct PublishedText {
    sites: Prepare,

    /// The batch failed because an index of its rows needs a plan that this
    /// build refuses (LIFE-98).
    pub(crate) refused: bool,
}

impl DeriveHook for PublishedText {
    fn flush(&mut self, relation: RelationKey, view: &BatchView) -> binding::Result<DerivedRows> {
        self.sites.flush(relation, view)
    }

    fn finish(&mut self, view: &BatchView) -> binding::Result<DerivedBatch> {
        let mut changed = BTreeMap::<_, BTreeSet<_>>::new();
        for (key, _) in view.changes().keys() {
            changed.entry(key.lineage).or_default().insert(key.relation);
        }
        self.sites.0.clear();
        for (lineage, relations) in changed {
            let sites = published_sites(view.snapshot(), lineage, &relations);
            self.refused = matches!(sites, Err(Error::Format(INVALID_PLAN)));
            self.sites.0.extend(sites?);
        }
        self.sites.finish(view)
    }

    fn write_indexes(&mut self, writer: &Writer) -> binding::Result<()> {
        self.sites.write_indexes(writer)
    }
}

/// Maintains the postings of each layout's sites.
#[derive(Default)]
pub(super) struct Prepare(pub Vec<Sites>, Vec<Change>);

impl DeriveHook for Prepare {
    fn flush(&mut self, _: RelationKey, _: &BatchView) -> binding::Result<DerivedRows> {
        Err(Error::Format("A text index is not a derived row relation"))
    }
    fn finish(&mut self, view: &BatchView) -> binding::Result<DerivedBatch> {
        // A page-budget retry prepares just the accepted prefix again.
        self.1.clear();
        for ((k, _), row) in view.changes() {
            for sites in self.0.iter().filter_map(|layout| layout.get(&k.lineage)) {
                for site in sites.values().filter(|site| site.relation == k.relation) {
                    self.1
                        .push((site.clone(), row.before.clone(), row.after.clone()));
                }
            }
        }
        Ok(DerivedBatch::default())
    }

    fn write_indexes(&mut self, w: &Writer) -> binding::Result<()> {
        let changes = &mut self.1;
        // The sequencer coalesces a batch by identity. Restore append
        // order within that batch before assigning fresh entry numbers.
        changes.sort_by_key(|(_, old, new)| {
            (
                old.is_none(),
                new.as_ref().and_then(|r| r.occurrence.clone()),
            )
        });
        for (site, old, new) in changes.drain(..) {
            change(w, &site, old.as_ref(), new.as_ref())?
        }
        Ok(())
    }
}

#[cfg(test)]
mod filtered;

#[cfg(test)]
pub(crate) mod tests {
    use super::{fixture::*, *};
    use commonfabric_core_exec::eval::{EvalCounters, postings::Postings};
    use commonfabric_core_kernel::LabelDictionary;

    pub(crate) fn search_plan() -> ExecutablePlan {
        let mut plan = fixture();
        plan.handlers.clear();
        plan.templates.clear();
        plan.functions.clear();
        plan.interface = InterfaceDef::default();
        plan.types.truncate(4);
        plan.types[1] = TypeDef::String;
        let relation = plan.relations.get_mut(&REL).unwrap();
        relation.fields.get_mut(&KEY).unwrap().storage = StorageClass::Column;
        relation.indexes.insert(
            SearchIndexId(0),
            IndexDef::Text {
                site: SiteId([3; 32]),
                fields: vec![TextSearchField {
                    column: KEY,
                    weight: Number::new(1.0),
                }],
                filter: None,
            },
        );
        plan.constants[0] = Constant::Value {
            ty: TypeId(1),
            value: Literal::String {
                value: "alp".into(),
            },
        };
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes[1] = QueryNode {
            row_type: ROW,
            operator: Operator::TextSearch {
                from: QueryEdge {
                    node: NodeId(0),
                    row_type: ROW,
                },
                index: SearchIndexId(0),
                text: QueryArgument::Constant { id: ConstantId(0) },
                mode: TextMatch::All,
                prefix: true,
            },
        };
        query.output.row_type = ROW;
        query.identity = ElementIdentity::Input { from: NodeId(0) };
        let view = plan.views.get_mut(&VIEW).unwrap();
        view.row_type = ROW;
        view.template = None;
        plan
    }

    fn large_backfill(store: &mut Store, plan: &ExecutablePlan, indexed: u32) -> Site {
        let site = Site::new(plan, &plan.queries[&QUERY], 0).unwrap();
        let relation = key(plan, REL);
        store.install_plan(plan).unwrap();
        let indexes = store.indexes(relation).unwrap();
        store
            .write(|w| w.prepare_text_site(site.index, b"previous"))
            .unwrap();
        // Distinct long tokens keep the partial posting list larger than one WAL batch.
        for start in (0..1024_u32).step_by(8) {
            store
                .write(|w| {
                    for n in start..start + 8 {
                        let mut id = [0; 32];
                        id[..4].copy_from_slice(&n.to_be_bytes());
                        let mut row = empty(id, [0; 32], 0, &indexes);
                        let value = format!("alpha {n:04}{}", "x".repeat(3000));
                        row.fields
                            .insert(KEY.0, Stored::text(&Text::from(value.as_str())));
                        w.upsert(relation, &row)?;
                        if n < indexed {
                            add(w, &site, &row)?;
                        }
                    }
                    Ok(())
                })
                .unwrap();
        }
        site
    }

    #[test]
    fn paired_text_page_retry_indexes_only_the_committed_setter() -> binding::Result<()> {
        use commonfabric_core_store::{
            log::{EventOutcome, RefusalReason},
            sequencer::{BatchLimits, BatchOptions, OverlayView, QueuedEvent, Sequencer},
        };
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("db"))?;
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        store.install_plan(&plan)?;
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation)?;
        let text =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())?;
        // Only two accepted outcomes grow the database past the early page
        // check. On retry the send has a refusal and the setter fits.
        let db = rusqlite::Connection::open(store.path())?;
        let page_size: i64 = db.pragma_query_value(None, "page_size", |r| r.get(0))?;
        db.execute_batch(&format!(
            "CREATE TABLE padding(data BLOB);
            CREATE TRIGGER oversized AFTER INSERT ON events
            WHEN new.ingress=2 AND new.outcome=(SELECT outcome FROM events WHERE ingress=1) BEGIN
                INSERT INTO padding VALUES(zeroblob({}));
            END;",
            page_size * (i64::from(binding::COMMIT_PAGES) + 1)
        ))?;
        let mut prepare = text.prepare();
        let event = |ingress| QueuedEvent {
            ingress,
            principal: [3; 32],
            target: vec![1],
            retry_key: None,
            plan_hash: hash.0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 12,
            random_seed: [1; 32],
        };
        let report = Sequencer::open(&mut store, BatchLimits::default())?.submit(
            vec![event(1), event(2)],
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut row = empty([event.ingress as u8; 32], [0; 32], 0, &indexes);
                let value = if event.ingress == 1 {
                    "alpha".to_owned()
                } else {
                    "alpha ".repeat(600)
                };
                row.fields
                    .insert(KEY.0, Stored::text(&Text::from(value.as_str())));
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.upserts.push((relation, row));
                Ok(overlay)
            },
            BatchOptions {
                derive: Some(&mut prepare),
                ..Default::default()
            },
        )?;
        assert_eq!((report.accepted, report.refused), (1, 1));
        assert_eq!(
            report.outcomes[1].1,
            EventOutcome::Refused(RefusalReason::CommitPages)
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM search_members", [], |r| r
                .get::<_, usize>(0))?,
            1
        );
        let site = text.sites[&plan.header.lineage][&QUERY]
            .clone()
            .for_owners([[0; 32]].into());
        assert_matches_scan(&store, &plan, &[(QUERY, site)].into(), Some(1));
        Ok(())
    }

    #[test]
    fn directory_search_keeps_one_part_when_an_unsearched_label_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let mut plan = search_plan();
        let fields = &mut plan.relations.get_mut(&REL).unwrap().fields;
        fields.insert(COUNT, fields[&KEY].clone());
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(COUNT, fields[&KEY].clone());
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let hash = executable_hash(&plan).unwrap();
        let sites =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        let site = &sites.sites[&plan.header.lineage][&QUERY];
        let mut row = empty([1; 32], [0; 32], 0, &store.indexes(relation).unwrap());
        row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
        row.fields
            .insert(COUNT.0, Stored::text(&Text::from("other")));
        row.field_labels.insert(KEY.0, 1);
        store
            .write(|w| {
                for id in [1, 2] {
                    row.id = [id; 32];
                    w.upsert(relation, &row)?;
                    change(w, site, None, Some(&row))?;
                }
                Ok(())
            })
            .unwrap();
        // Replacing a posting first removes its membership, even if the
        // replacement would restore the same part and entry number.
        let db = rusqlite::Connection::open(store.path()).unwrap();
        db.execute_batch(
            "CREATE TRIGGER no_reindex BEFORE DELETE ON search_members BEGIN
               SELECT RAISE(ABORT, 'unexpected posting replacement');
             END;",
        )
        .unwrap();
        let mut relabeled = row.clone();
        relabeled.field_labels.insert(COUNT.0, 2);
        let mut derived = relabeled.clone();
        derived.labels.derived = 3;
        for (old, new) in [(&row, &relabeled), (&relabeled, &derived)] {
            store
                .write(|w| {
                    w.upsert(relation, new)?;
                    change(w, site, Some(old), Some(new))
                })
                .unwrap();
        }
        store
            .read(|s| {
                let parts = s.text_classes_for(site.index, &row.owner)?;
                assert_eq!(parts.len(), 1);
                assert_eq!(parts[0].1, [0, 1]);
                assert_eq!(s.text_numbers(site.index, &row.owner)?.len(), 2);
                assert!(!s.projection_admitted(relation, &row.owner, |_| true, |id| id != 2)?);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn directory_search_waits_for_the_relation_and_a_complete_backfill() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let ensure = |store: &mut Store| {
            ExecSpaceCore::ensure_directory_text(store, &plan, hash, &mut Checked::default())
                .unwrap()
        };
        assert!(ensure(&mut store).sites.is_empty());
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let mut row = empty([1; 32], [0; 32], 0, &store.indexes(relation).unwrap());
        row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
        let index = ensure(&mut store).sites[&plan.header.lineage][&QUERY].index;
        store.clear_text_site(index.id).unwrap();
        store
            .write(|w| {
                w.upsert(relation, &row)?;
                row.id = [2; 32];
                w.upsert(relation, &row)
            })
            .unwrap();
        // Force one indivisible posting write past the WAL frame budget.
        let db = rusqlite::Connection::open(store.path()).unwrap();
        db.execute_batch(
            "CREATE TABLE padding(data BLOB);
             CREATE TRIGGER oversized AFTER INSERT ON search_members
             WHEN (SELECT count(*) FROM search_members WHERE idx=NEW.idx)=2 BEGIN
               INSERT INTO padding VALUES(zeroblob(3145728));
             END;",
        )
        .unwrap();
        assert!(ensure(&mut store).sites.is_empty());
        store
            .read(|s| {
                assert!(ExecSpaceCore::directory_site(s, &plan, hash, QUERY)?.is_none());
                assert_eq!(s.scan_relation(relation)?.len(), 2);
                Ok(())
            })
            .unwrap();
        // The same failure during on-demand root installation must also
        // erase the first committed row before a scan-only write can run.
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut sites = Sites::new();
        install(&mut store, &assets, &mut sites, None).unwrap();
        install(
            &mut store,
            &assets,
            &mut sites,
            Some((hash, &[QUERY].into())),
        )
        .unwrap();
        assert!(sites.is_empty());
        let members: usize = db
            .query_row("SELECT count(*) FROM search_members", [], |r| r.get(0))
            .unwrap();
        assert_eq!(members, 0);
        store.write(|w| w.delete(relation, &[1; 32])).unwrap();
        db.execute_batch("DROP TRIGGER oversized").unwrap();
        assert_eq!(
            ensure(&mut store).sites[&plan.header.lineage][&QUERY].index,
            index
        );
        assert_eq!(
            store
                .read(|s| s.text_numbers(index, &row.owner))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn retired_large_directory_site_clears_within_the_wal_bound() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let mut plan = search_plan();
        large_backfill(&mut store, &plan, 0);
        let hash = executable_hash(&plan).unwrap();
        let sites =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        let index = sites.sites[&plan.header.lineage][&QUERY].index;
        plan.queries.clear();
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.deletes.push((key(&plan, REL), [0; 32]));
        let db = rusqlite::Connection::open(store.path()).unwrap();
        // Simulate a crash after the first commit of a large retirement.
        store.write(|w| w.unpublish_text_site(index)).unwrap();
        drop(store);
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let batch = ExecSpaceCore::directory_text(
            &mut store,
            Some(&plan),
            PlanHash([7; 32]),
            &mut Checked::default(),
            &overlay,
        )
        .unwrap();
        assert!(batch.sites.is_empty());
        let count: usize = db
            .query_row(
                "SELECT count(*) FROM search_members WHERE idx=?",
                [index.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    }

    #[test]
    fn retired_directory_site_forgets_deleted_rows() {
        rebuild_directory_site(None, Between::Writes);
    }

    #[test]
    fn retired_directory_site_reindexes_updated_rows() {
        rebuild_directory_site(Some("replacement"), Between::Writes);
    }

    #[test]
    fn retired_site_recovers_orphaned_and_changed_members() {
        for replacement in [Some("replacement"), None] {
            rebuild_directory_site(replacement, Between::Interrupted);
        }
    }

    // LIFE-17. A plan without a search can write rows and never look for the
    // projections of the plan before it.
    #[test]
    fn a_returning_plan_rebuilds_a_site_that_another_plan_did_not_maintain() {
        for replacement in [Some("replacement"), None] {
            rebuild_directory_site(replacement, Between::OtherPlan);
        }
    }

    /// What reaches the rows between two uses of one site.
    #[derive(Clone, Copy, PartialEq)]
    enum Between {
        Writes,
        Interrupted,
        OtherPlan,
    }

    fn rebuild_directory_site(replacement: Option<&str>, between: Between) {
        use commonfabric_core_store::search::{Access, RowMode, Source, Window};

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        store.install_plan(&plan).unwrap();
        let indexes = store.indexes(relation).unwrap();
        let row = |id, text: &str| {
            let mut row = empty([id; 32], [0; 32], 0, &indexes);
            row.fields.insert(KEY.0, Stored::text(&Text::from(text)));
            row
        };
        let token = "orchidplainswoodpeckerjanuary";
        let old = row(1, token);
        store
            .write(|w| {
                w.upsert(relation, &old)?;
                w.upsert(relation, &row(2, "alpha alpha"))
            })
            .unwrap();
        let ensure = |store: &mut Store, hash| {
            ExecSpaceCore::ensure_directory_text(store, &plan, hash, &mut Checked::default())
                .unwrap()
        };
        let index = ensure(&mut store, hash).sites[&plan.header.lineage][&QUERY].index;
        let successor = PlanHash([7; 32]);
        match between {
            Between::Writes => {}
            Between::Interrupted => store.write(|w| w.unpublish_text_site(index)).unwrap(),
            Between::OtherPlan => store
                .write(|w| w.advance_instances(&plan, successor))
                .unwrap(),
        }
        let new = replacement.map(|text| row(1, text));
        let other = if between == Between::OtherPlan {
            None
        } else if between == Between::Interrupted {
            // Bypass retirement to reproduce a stale unpublished projection.
            Some(ensure(&mut store, successor))
        } else {
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            if let Some(row) = &new {
                overlay.upserts.push((relation, row.clone()));
            } else {
                overlay.deletes.push((relation, old.id));
            }
            Some(
                ExecSpaceCore::directory_text(
                    &mut store,
                    Some(&plan),
                    successor,
                    &mut Checked::default(),
                    &overlay,
                )
                .unwrap(),
            )
        };
        store
            .write(|w| {
                if let Some(other) = &other {
                    let site = &other.sites[&plan.header.lineage][&QUERY];
                    change(w, site, Some(&old), new.as_ref())?;
                }
                match &new {
                    Some(row) => w.upsert(relation, row),
                    None => w.delete(relation, &old.id).map(|_| ()),
                }
            })
            .unwrap();
        if between == Between::Writes {
            store
                .retain_and_reclaim(binding::Retention {
                    keep_from: 0,
                    now_ms: 0,
                    retry_window_ms: 0,
                    vacuum_pages: 64,
                })
                .unwrap();
            assert_eq!(store.wal_bytes().unwrap(), 0);
            let bytes = std::fs::read(store.path()).unwrap();
            assert!(!bytes.windows(token.len()).any(|s| s == token.as_bytes()));
        }
        if between == Between::OtherPlan {
            store.write(|w| w.advance_instances(&plan, hash)).unwrap();
        }
        let rebuilt = ensure(&mut store, hash);
        assert_eq!(rebuilt.sites[&plan.header.lineage][&QUERY].index, index);
        let db = rusqlite::Connection::open(store.path()).unwrap();
        let count = 1 + usize::from(new.is_some());
        let totals: (usize, usize, usize, usize) = db
            .query_row(
                "SELECT (SELECT count(*) FROM search_members WHERE idx=?1),
                    (SELECT sum(n_rows) FROM search_presence WHERE idx=?1),
                    sum(n_rows), sum(n_tokens)
             FROM search_stats JOIN search_parts USING(part) WHERE idx=?1",
                [index.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(totals, (count, count, count, count + 1));
        let terms = db
            .prepare(
                "SELECT term,df FROM search_term_stats JOIN search_parts USING(part)
             WHERE idx=? ORDER BY term",
            )
            .unwrap()
            .query_map([index.id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, usize>(1)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let expected = ["alpha"]
            .into_iter()
            .chain(replacement)
            .map(|term| (term.to_owned(), 1))
            .collect::<Vec<_>>();
        assert_eq!(terms, expected);
        store
            .read(|s| {
                let mut dictionary = LabelDictionary::new();
                let classes = s.text_classes_for(index, &old.owner)?;
                assert_eq!(classes.len(), 1);
                let class = classes[0].0;
                let mut access = Access {
                    known_existence: &[0].into(),
                    readable: &[(class, dictionary.public())].into(),
                    dictionary: &mut dictionary,
                    mode: RowMode::Strict,
                };
                for (term, id) in [
                    (token, None),
                    ("alpha", Some(2)),
                    ("replacement", replacement.map(|_| 1)),
                ] {
                    let hits = s
                        .rank_text(
                            &[Source {
                                index,
                                equality: &old.owner,
                            }],
                            &mut access,
                            &Text::from(term),
                            &Default::default(),
                            Window {
                                offset: 0,
                                limit: 10,
                                after: None,
                            },
                        )
                        .unwrap()
                        .output
                        .hits;
                    assert_eq!(
                        hits.iter().map(|h| &h.cursor.row.id).collect::<Vec<_>>(),
                        id.map(|i| vec![i; 32]).iter().collect::<Vec<_>>()
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn directory_text_retirement_keeps_entry_order_through_reopen_and_explicit_reset() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        store.install_plan(&plan).unwrap();
        let indexes = store.indexes(relation).unwrap();
        let row = |id| {
            let mut row = empty([id; 32], [0; 32], 0, &indexes);
            row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
            row
        };
        store
            .write(|w| {
                for id in [4, 2, 3] {
                    w.upsert(relation, &row(id))?;
                }
                Ok(())
            })
            .unwrap();
        let sites =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        let site = &sites.sites[&plan.header.lineage][&QUERY];
        let numbers = |store: &Store| {
            store
                .read(|s| s.text_numbers(site.index, &[0; 32]))
                .unwrap()
        };
        let before = numbers(&store);
        assert!(before[&[2; 32]] < before[&[3; 32]] && before[&[3; 32]] < before[&[4; 32]]);
        store
            .write(|w| {
                change(w, site, Some(&row(4)), None)?;
                w.delete(relation, &[4; 32])?;
                w.upsert(relation, &row(1))?;
                change(w, site, None, Some(&row(1)))?;
                w.unpublish_text_site(site.index)
            })
            .unwrap();
        let appended = numbers(&store);
        assert!(appended[&[1; 32]] > before[&[4; 32]]);
        drop(store);
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let installed =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        let retired = &installed.sites[&plan.header.lineage][&QUERY];
        assert!(retired.scan_only);
        assert_eq!(retired.index, site.index);
        assert!(store.read(|s| s.text_site_retired(site.index.id)).unwrap());
        assert!(
            store
                .read(|s| ExecSpaceCore::directory_site(s, &plan, hash, QUERY))
                .unwrap()
                .unwrap()
                .scan_only
        );
        let definition = Layout::Directory.definition(plan.header.lineage, hash, QUERY);
        assert!(matches!(
            store.write(|w| w.prepare_text_site(site.index, &definition)),
            Err(Error::TextIndexRetired)
        ));
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        overlay.upserts.push((relation, row(5)));
        let batch = ExecSpaceCore::directory_text(
            &mut store,
            Some(&plan),
            hash,
            &mut Checked::default(),
            &overlay,
        )
        .unwrap();
        let retired = &batch.sites[&plan.header.lineage][&QUERY];
        assert!(retired.scan_only);
        store
            .write(|w| {
                w.upsert(relation, &row(5))?;
                change(w, retired, None, Some(&row(5)))
            })
            .unwrap();
        let mut appended = appended;
        let next = store
            .read(|s| s.text_number(REL.0, &[5; 32]))
            .unwrap()
            .unwrap();
        assert!(next > appended[&[1; 32]]);
        assert!(store.read(|s| s.text_site_retired(site.index.id)).unwrap());
        appended.insert([5; 32], next);
        store.clear_text_site(site.index.id).unwrap();
        ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
            .unwrap();
        store.write(|w| w.retire_text_sites(0)).unwrap();
        let published = store
            .read(|s| ExecSpaceCore::directory_site(s, &plan, hash, QUERY))
            .unwrap()
            .unwrap();
        assert_eq!(published.index, site.index);
        assert_eq!(numbers(&store), appended);
    }

    /// A search over the first of two text fields.
    fn two_field_plan() -> ExecutablePlan {
        let mut plan = search_plan();
        let fields = &mut plan.relations.get_mut(&REL).unwrap().fields;
        fields.insert(COUNT, fields[&KEY].clone());
        let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
            unreachable!()
        };
        fields.insert(COUNT, fields[&KEY].clone());
        plan
    }

    /// Points the search of query `id` at one field, adding the query to the
    /// plan if it is absent.
    fn search_field(plan: &mut ExecutablePlan, id: QueryId, field: FieldId, weight: f64) {
        let index = SearchIndexId(id.0);
        let mut query = plan.queries[&QUERY].clone();
        let Operator::TextSearch { index: used, .. } = &mut query.nodes[1].operator else {
            unreachable!()
        };
        *used = index;
        plan.queries.insert(id, query);
        let relation = plan.relations.get_mut(&REL).unwrap();
        relation.indexes.insert(
            index,
            IndexDef::Text {
                site: SiteId([3 + id.0 as u8; 32]),
                fields: vec![TextSearchField {
                    column: field,
                    weight: Number::new(weight),
                }],
                filter: None,
            },
        );
    }

    /// A space that saves one revision after another, and serves each from
    /// both layouts.
    struct Upgraded {
        dir: tempfile::TempDir,
        store: Store,
        events: u64,
    }

    impl Upgraded {
        fn new(plan: &ExecutablePlan) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(dir.path().join("db")).unwrap();
            let mut space = Self {
                dir,
                store,
                events: 0,
            };
            space.save(plan);
            space
        }

        fn save(&mut self, plan: &ExecutablePlan) {
            let bytes = b"source".to_vec();
            let source = binding::SourceBundleRecord {
                bundle_hash: commonfabric_core_ir::bundle::content_hash(&bytes),
                entry: "main.tsx".into(),
                compiler_version: "1".into(),
                bytes,
            };
            self.store
                .install_plan_with_source(plan, Some(&source))
                .unwrap();
        }

        fn assets(&self, plan: &ExecutablePlan) -> PlanAssets {
            let file = self.dir.path().join("search.plan");
            std::fs::write(&file, encode_executable(plan).unwrap()).unwrap();
            PlanAssets::load(&[file]).unwrap()
        }

        /// Reopens the space and loads the root sites and the directory
        /// sites of the running plan, building those that are missing.
        fn open_sites(&mut self, plan: &ExecutablePlan) -> [BTreeMap<QueryId, Site>; 2] {
            let hash = executable_hash(plan).unwrap();
            let lineage = plan.header.lineage;
            let assets = self.assets(plan);
            let queries = plan.queries.keys().copied().collect();
            self.store = Store::open_in_memory().unwrap();
            self.store = Store::open(self.dir.path().join("db")).unwrap();
            let mut roots = Sites::new();
            install(&mut self.store, &assets, &mut roots, None).unwrap();
            let demand = Some((hash, &queries));
            install(&mut self.store, &assets, &mut roots, demand).unwrap();
            let mut directory = ExecSpaceCore::ensure_directory_text(
                &mut self.store,
                plan,
                hash,
                &mut Checked::default(),
            )
            .unwrap();
            [
                roots.remove(&lineage).unwrap(),
                directory.sites.remove(&lineage).unwrap(),
            ]
        }

        /// Commits rows through the hook of the engine, which has loaded no
        /// site yet.
        fn write(&mut self, plan: &ExecutablePlan, rows: &[Row]) {
            use commonfabric_core_store::sequencer::{BatchLimits, Sequencer};
            let assets = self.assets(plan);
            let mut prepare = root_writes(&self.store, &assets, Sites::new()).unwrap();
            self.events += 1;
            let event = QueuedEvent {
                ingress: self.events,
                principal: [1; 32],
                target: vec![1],
                retry_key: None,
                plan_hash: executable_hash(plan).unwrap().0,
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 1,
                random_seed: [1; 32],
            };
            let options = BatchOptions {
                derive: Some(&mut prepare),
                ..Default::default()
            };
            Sequencer::open(&mut self.store, BatchLimits::default())
                .unwrap()
                .submit(
                    vec![event],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        let rows = rows.iter().cloned();
                        overlay
                            .upserts
                            .extend(rows.map(|row| (key(plan, REL), row)));
                        Ok(overlay)
                    },
                    options,
                )
                .unwrap();
        }

        fn row(&self, plan: &ExecutablePlan, id: u8, first: &str, second: &str) -> Row {
            let indexes = self.store.indexes(key(plan, REL)).unwrap();
            let mut row = empty([id; 32], [0; 32], 0, &indexes);
            for (field, text) in [(KEY, first), (COUNT, second)] {
                row.fields.insert(field.0, Stored::text(&Text::from(text)));
            }
            row
        }

        /// Makes any new posting fail until `allow_postings`.
        fn refuse_postings(&self) {
            self.sql(
                "CREATE TRIGGER no_postings BEFORE INSERT ON search_members
                 BEGIN SELECT RAISE(ABORT, 'unexpected posting'); END;",
            );
        }

        fn allow_postings(&self) {
            self.sql("DROP TRIGGER no_postings;");
        }

        fn sql(&self, sql: &str) {
            let db = rusqlite::Connection::open(self.dir.path().join("db")).unwrap();
            db.execute_batch(sql).unwrap();
        }

        /// Counts the rows in each index.
        fn members(&self) -> Vec<(u32, usize)> {
            let db = rusqlite::Connection::open(self.dir.path().join("db")).unwrap();
            db.prepare("SELECT idx, count(*) FROM search_members GROUP BY idx ORDER BY idx")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        }

        fn assert_hits(
            &self,
            plan: &ExecutablePlan,
            sites: &[BTreeMap<QueryId, Site>; 2],
            count: Option<usize>,
        ) {
            let [roots, directory] = sites.clone();
            let directory = directory
                .into_iter()
                .map(|(id, site)| (id, site.for_owners([[0; 32]].into())))
                .collect();
            for sites in [roots, directory] {
                assert!(!sites[&QUERY].scan_only);
                assert_matches_scan(&self.store, plan, &sites, count);
            }
        }
    }

    fn indexes(sites: &[BTreeMap<QueryId, Site>; 2], id: QueryId) -> [u32; 2] {
        [0, 1].map(|layout: usize| sites[layout][&id].index.id)
    }

    // SEARCH-17. Neither a weight nor any other part of the plan is in a
    // posting.
    #[test]
    fn an_upgrade_keeps_the_indexes_of_unchanged_fields_in_both_layouts() {
        let first = two_field_plan();
        let mut unrelated = first.clone();
        unrelated.types.push(TypeDef::Bool);
        let mut weighted = first.clone();
        search_field(&mut weighted, QUERY, KEY, 3.0);
        for next in [unrelated, weighted] {
            let mut space = Upgraded::new(&first);
            let rows = [
                space.row(&first, 1, "alpha", "alpha"),
                space.row(&first, 2, "beta", "alpha"),
            ];
            space.write(&first, &rows);
            let before = space.open_sites(&first);
            space.assert_hits(&first, &before, Some(1));
            space.refuse_postings();
            space.save(&next);
            let after = space.open_sites(&next);
            assert_eq!(indexes(&after, QUERY), indexes(&before, QUERY));
            space.assert_hits(&next, &after, Some(1));
            space.allow_postings();

            // The first commits after an upgrade reach the kept indexes.
            space.save(&first);
            let row = space.row(&first, 3, "alphabet", "beta");
            space.write(&first, &[row]);
            space.refuse_postings();
            let reopened = space.open_sites(&first);
            space.assert_hits(&first, &reopened, Some(2));
            space.allow_postings();
            // A viewer who may not read one searched value is refused.
            let mut private = space.row(&first, 2, "gamma", "alpha");
            private.field_labels.insert(KEY.0, 1);
            space.write(&first, &[private]);
            space.refuse_postings();
            space.save(&next);
            let after = space.open_sites(&next);
            space.assert_hits(&next, &after, None);
        }
    }

    #[test]
    fn an_upgrade_that_reorders_the_searches_keeps_each_index() {
        let other = QueryId(QUERY.0 + 1);
        let mut first = two_field_plan();
        search_field(&mut first, other, COUNT, 1.0);
        let mut swapped = first.clone();
        search_field(&mut swapped, QUERY, COUNT, 1.0);
        search_field(&mut swapped, other, KEY, 1.0);
        let mut removed = two_field_plan();
        search_field(&mut removed, QUERY, COUNT, 1.0);
        let mut space = Upgraded::new(&first);
        let rows = [
            space.row(&first, 1, "alpha", "alpha"),
            space.row(&first, 2, "beta", "alpha"),
        ];
        space.write(&first, &rows);
        let before = space.open_sites(&first);
        space.assert_hits(&first, &before, Some(1));
        space.refuse_postings();

        space.save(&swapped);
        let after = space.open_sites(&swapped);
        assert_eq!(indexes(&after, QUERY), indexes(&before, other));
        assert_eq!(indexes(&after, other), indexes(&before, QUERY));
        space.assert_hits(&swapped, &after, Some(2));

        // The kept root index has a higher number than the removed one.
        space.save(&removed);
        let after = space.open_sites(&removed);
        assert_eq!(indexes(&after, QUERY), indexes(&before, other));
        space.assert_hits(&removed, &after, Some(2));
        let members = space.members();
        assert_eq!(members, indexes(&after, QUERY).map(|index| (index, 2)));

        // A new search takes the free number.
        space.allow_postings();
        space.save(&first);
        let after = space.open_sites(&first);
        assert_eq!(indexes(&after, other), indexes(&before, other));
        assert_eq!(indexes(&after, QUERY)[0], indexes(&before, QUERY)[0]);
        space.assert_hits(&first, &after, Some(1));
    }

    #[test]
    fn an_upgrade_to_another_searched_field_rebuilds_the_indexes() {
        let first = two_field_plan();
        let mut second = first.clone();
        search_field(&mut second, QUERY, COUNT, 1.0);
        let mut space = Upgraded::new(&first);
        let rows = [
            space.row(&first, 1, "alpha", "beta"),
            space.row(&first, 2, "alpha", "alpha"),
        ];
        space.write(&first, &rows);
        let sites = space.open_sites(&first);
        space.assert_hits(&first, &sites, Some(2));
        space.save(&second);
        let sites = space.open_sites(&second);
        space.assert_hits(&second, &sites, Some(1));
    }

    #[test]
    fn a_plan_that_missed_writes_of_another_rebuilds_the_indexes() {
        let first = two_field_plan();
        let mut without = first.clone();
        without.queries.clear();
        without.views.clear();
        without.relations.get_mut(&REL).unwrap().indexes.clear();
        let mut space = Upgraded::new(&first);
        let rows = [
            space.row(&first, 1, "alpha", "alpha"),
            space.row(&first, 2, "beta", "alpha"),
        ];
        space.write(&first, &rows);
        let sites = space.open_sites(&first);
        space.assert_hits(&first, &sites, Some(1));
        space.save(&without);
        let rows = [
            space.row(&without, 1, "gamma", "alpha"),
            space.row(&without, 2, "alpha", "alpha"),
            space.row(&without, 3, "alpha", "alpha"),
        ];
        space.write(&without, &rows);
        space.save(&first);
        let sites = space.open_sites(&first);
        space.assert_hits(&first, &sites, Some(2));
    }

    #[test]
    fn cold_search_batches_a_populated_relation_and_reuses_the_publication() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let mut row = empty([0; 32], [0; 32], 0, &store.indexes(relation).unwrap());
        row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
        for start in (0..4096_u32).step_by(256) {
            store
                .write(|w| {
                    for n in start..start + 256 {
                        row.id[..4].copy_from_slice(&n.to_be_bytes());
                        w.upsert(relation, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let mut sites = Sites::new();
        let queries = [QUERY].into();
        install(&mut store, &assets, &mut sites, None).unwrap();
        store.take_work();
        let start = std::time::Instant::now();
        install(&mut store, &assets, &mut sites, Some((hash, &queries))).unwrap();
        let work = store.take_work();
        eprintln!("Cold text build {:?} {work:?}", start.elapsed());
        assert!(work.transactions < 32 && work.syncs < 32, "{work:?}");
        assert!(sites[&plan.header.lineage].contains_key(&QUERY));
        install(&mut store, &assets, &mut sites, Some((hash, &queries))).unwrap();
        assert_eq!(store.take_work().syncs, 0);
    }

    #[test]
    fn cold_search_publishes_an_empty_relation_before_the_first_event() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        store.install_plan(&plan).unwrap();
        let mut sites = Sites::new();
        install(&mut store, &assets, &mut sites, None).unwrap();
        assert!(sites[&plan.header.lineage].contains_key(&QUERY));
    }

    #[test]
    fn removed_root_resumes_physical_cleanup_after_unpublication() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let mut store = Store::open(&path).unwrap();
        let site = large_backfill(&mut store, &plan, 1024);
        store
            .write(|w| w.publish_text_site(site.index, b"previous"))
            .unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        let count = |table: &str| {
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                r.get::<_, usize>(0)
            })
            .unwrap()
        };
        assert_eq!(count("search_members"), 1024);
        assert!(count("search_term_stats") > 0);
        // The first retirement commit is durable, with the postings still on disk.
        store.write(|w| w.unpublish_text_site(site.index)).unwrap();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        let replacement = fixture();
        let file = dir.path().join("replacement.plan");
        std::fs::write(&file, encode_executable(&replacement).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        install(&mut store, &assets, &mut Sites::new(), None).unwrap();
        for table in [
            "search_formats",
            "search_members",
            "search_parts",
            "search_presence",
            "search_stats",
            "search_term_stats",
            "text_classes",
            "text_sites",
            "root_text_sites",
        ] {
            assert_eq!(count(table), 0, "{table}");
        }
        assert_eq!(count("sqlite_schema WHERE name LIKE 'search_00000000%'"), 0);
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    }

    #[test]
    fn unchanged_root_indexes_a_write_after_asset_replacement_before_subscription() {
        use commonfabric_core_store::sequencer::{BatchLimits, Sequencer};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let mut other = fixture();
        other.header.lineage = LineageId([77; 32]);
        let sibling = dir.path().join("other.plan");
        std::fs::write(&sibling, encode_executable(&other).unwrap()).unwrap();
        let assets = Arc::new(PlanAssets::load(&[file.clone(), sibling.clone()]).unwrap());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        let mut bindings = BrowserBindings::new(assets, vec![], Default::default());
        bindings.install_indexes(&mut store).unwrap();
        other.types.push(TypeDef::Bool);
        std::fs::write(&sibling, encode_executable(&other).unwrap()).unwrap();
        bindings.replace_assets(Arc::new(PlanAssets::load(&[file, sibling]).unwrap()));
        let relation = key(&plan, REL);
        let mut row = empty([3; 32], [0; 32], 0, &store.indexes(relation).unwrap());
        row.fields
            .insert(KEY.0, Stored::text(&Text::from("alphabet")));
        let mut prepare = root_writes(&store, &bindings.assets, bindings.text_sites()).unwrap();
        let event = QueuedEvent {
            ingress: 1,
            principal: [1; 32],
            target: vec![1],
            retry_key: None,
            plan_hash: executable_hash(&plan).unwrap().0,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: 1,
            random_seed: [1; 32],
        };
        Sequencer::open(&mut store, BatchLimits::default())
            .unwrap()
            .submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![1]));
                    overlay.upserts.push((relation, row.clone()));
                    Ok(overlay)
                },
                BatchOptions {
                    derive: Some(&mut prepare),
                    ..Default::default()
                },
            )
            .unwrap();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        bindings.install_indexes(&mut store).unwrap();
        assert_matches_scan(
            &store,
            &plan,
            &bindings.sites[&plan.header.lineage],
            Some(1),
        );
    }

    #[test]
    fn cold_search_survives_directory_verb_admission() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        store.install_plan(&plan).unwrap();
        let mut sites = Sites::new();
        let queries = [QUERY].into();
        install(&mut store, &assets, &mut sites, Some((hash, &queries))).unwrap();
        let index = sites[&plan.header.lineage][&QUERY].index;
        let batch =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        let lineage = plan.header.lineage;
        let directory = &batch.sites[&lineage][&QUERY];
        let root = &batch.roots[&lineage][&QUERY];
        assert_eq!(root.index, index);
        let relation = key(&plan, REL);
        let mut row = empty([6; 32], [3; 32], 0, &store.indexes(relation).unwrap());
        row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
        store
            .write(|w| {
                w.upsert(relation, &row)?;
                change(w, directory, None, Some(&row))?;
                change(w, root, None, Some(&row))
            })
            .unwrap();
        let number = store
            .read(|s| s.text_number(REL.0, &row.id))
            .unwrap()
            .unwrap();
        let prepare = root_writes(&store, &assets, sites).unwrap();
        let mut edited = row.clone();
        edited
            .fields
            .insert(KEY.0, Stored::text(&Text::from("beta")));
        for (before, after) in [(&row, Some(&edited)), (&edited, None)] {
            store
                .read(|s| {
                    assert_eq!(
                        s.text_numbers(directory.index, &row.owner)?[&row.id],
                        number
                    );
                    assert_eq!(
                        s.text_site(&Layout::Root.definition(lineage, hash, QUERY))?,
                        Some(index.id)
                    );
                    Ok(())
                })
                .unwrap();
            store
                .write(|w| {
                    for layout in &prepare.0 {
                        change(w, &layout[&lineage][&QUERY], Some(before), after)?;
                    }
                    if let Some(row) = after {
                        w.upsert(relation, row)?;
                    } else {
                        w.delete(relation, &row.id)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        assert!(
            store
                .read(|s| s.text_numbers(directory.index, &row.owner))
                .unwrap()
                .is_empty()
        );
    }

    /// Takes a maintenance turn as a mounted space does, and returns whether it
    /// ended a build.
    fn turn(store: &mut Store, checked: &mut Checked) -> bool {
        assert!(store.text_maintenance_pending());
        if store.text_build_turn() {
            return ExecSpaceCore::advance_text_build(store, checked).unwrap();
        }
        store.maintain_text_indexes().unwrap();
        false
    }

    /// A store whose rows arrived in another order than that of their
    /// identifiers. Every fifth row belongs to a person.
    fn unindexed(path: &std::path::Path, plan: &ExecutablePlan, rows: u32) -> Store {
        let mut store = Store::open(path).unwrap();
        let relation = key(plan, REL);
        store.install_plan(plan).unwrap();
        let indexes = store.indexes(relation).unwrap();
        for start in (0..rows).step_by(500) {
            store
                .write(|w| {
                    for n in start..rows.min(start + 500) {
                        let row = arrived(n, &indexes);
                        w.upsert(relation, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        store
    }

    /// Whether the row that arrived as number `n` belongs to the space, and
    /// not to a person.
    fn shared(n: u32) -> bool {
        !n.is_multiple_of(5)
    }

    /// The row that arrived as number `n`.
    fn arrived(n: u32, indexes: &[commonfabric_core_store::schema::Index]) -> Row {
        let mut id = [0; 32];
        id[..4].copy_from_slice(&n.wrapping_mul(0x9E37_79B1).to_be_bytes());
        let person = u32::from(!shared(n));
        let mut row = empty(id, [(n % 3) as u8; 32], person, indexes);
        let value = format!("alpha w{} n{n}", n % 7);
        row.fields
            .insert(KEY.0, Stored::text(&Text::from(value.as_str())));
        row
    }

    /// Everything that an index stores for its rows, apart from how FTS5
    /// divides its postings.
    fn entries(path: &std::path::Path) -> Vec<Vec<String>> {
        let db = rusqlite::Connection::open(path).unwrap();
        [
            "SELECT n||' '||hex(id) FROM search_rows ORDER BY n",
            "SELECT idx||' '||n||' '||part||' '||existence||' '||hex(position)
             FROM search_members ORDER BY idx,n",
            "SELECT part||' '||idx||' '||hex(vals) FROM search_parts ORDER BY part",
            "SELECT part||' '||term||' '||df FROM search_term_stats ORDER BY part,term",
            "SELECT part||' '||field||' '||n_rows||' '||n_tokens FROM search_stats ORDER BY part,field",
        ]
        .map(|sql| {
            let mut select = db.prepare(sql).unwrap();
            let rows = select.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        })
        .into()
    }

    #[test]
    fn a_build_gives_the_entries_of_a_walk_by_identifier() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        let ensure = |store: &mut Store| {
            ExecSpaceCore::ensure_directory_text(store, &plan, hash, &mut Checked::default())
                .unwrap()
        };
        let definition = Layout::Directory.definition(plan.header.lineage, hash, QUERY);
        let begin = |store: &mut Store| {
            let ordinal = store
                .write(|w| w.directory_text_ordinal(&definition))
                .unwrap();
            let site = Site::new(&plan, &plan.queries[&QUERY], ordinal).unwrap();
            assert!(prepare(store, &site, &definition).unwrap());
            let mut rows = store.read(|s| s.scan_relation(relation)).unwrap();
            rows.sort_by_key(|row| row.id);
            (site, rows)
        };

        // The numbers and the entries of a row were written together, row by
        // row in the order of the identifiers.
        let path = dir.path().join("expected");
        let mut expected = unindexed(&path, &plan, 300);
        let (site, rows) = begin(&mut expected);
        expected
            .write(|w| {
                rows.iter().try_for_each(|row| add(w, &site, row))?;
                w.publish_text_site(site.index, &definition)
            })
            .unwrap();
        let expected = entries(&path);
        assert_eq!(expected[0].len(), 240);

        // A server that stops leaves some of the numbers, or some entries.
        for (numbers, added) in [(0, 0), (100, 0), (300, 100)] {
            let path = dir.path().join(format!("{numbers}-{added}"));
            let mut store = unindexed(&path, &plan, 300);
            if numbers != 0 {
                let (site, rows) = begin(&mut store);
                store
                    .write(|w| {
                        w.number_text_rows(relation, &[], None, site.index, numbers)?;
                        rows[..added].iter().try_for_each(|row| add(w, &site, row))
                    })
                    .unwrap();
                drop(store);
                store = Store::open(&path).unwrap();
            }
            ensure(&mut store);
            assert!(
                entries(&path) == expected,
                "{numbers} numbers, {added} entries"
            );
        }
    }

    /// The entries of the only index by the row's number and by the values of
    /// its part. The numbers of the parts depend on the order of the writes.
    fn contents(path: &std::path::Path) -> Vec<Vec<String>> {
        let db = rusqlite::Connection::open(path).unwrap();
        [
            "SELECT m.n||' '||hex(r.id)||' '||hex(p.vals)||' '||p.conf||' '||m.existence||' '||hex(m.position)
             FROM search_members m JOIN search_parts p USING(part) LEFT JOIN search_rows r USING(n)
             ORDER BY m.n",
            "SELECT hex(p.vals)||' '||term||' '||df
             FROM search_term_stats JOIN search_parts p USING(part) ORDER BY 1",
            "SELECT hex(p.vals)||' '||field||' '||n_rows||' '||n_tokens
             FROM search_stats JOIN search_parts p USING(part) ORDER BY 1",
        ]
        .map(|sql| {
            let mut select = db.prepare(sql).unwrap();
            let rows = select.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        })
        .into()
    }

    #[test]
    fn commits_go_on_while_an_index_is_built_in_turns() {
        const ROWS: u32 = 2500;
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        let ensure = |store: &mut Store, checked: &mut Checked| {
            ExecSpaceCore::ensure_directory_text(store, &plan, hash, checked).unwrap()
        };
        let id = |n: u32| arrived(n, &[]).id;
        // A second restart comes while the storage of the first build is erased.
        for (restart, mut again) in [
            (None, false),
            (Some(3), false),
            (Some(20), false),
            (Some(20), true),
        ] {
            let case = format!("{restart:?} {again}");
            let path = dir.path().join(&case);
            let mut store = unindexed(&path, &plan, ROWS);
            let indexes = store.indexes(relation).unwrap();
            let checked = &mut Checked::default();
            let mut sites = ensure(&mut store, checked);
            let mut live: BTreeSet<_> = (0..ROWS).collect();
            let (mut next, mut steps) = (ROWS, 0);
            loop {
                let done = turn(&mut store, checked);
                steps += 1;
                let clearing = store
                    .text_builds()
                    .any(|b| format!("{b:?}").contains("Clear"));
                if restart == Some(steps) || again && clearing {
                    again &= !clearing;
                    drop(store);
                    store = Store::open(&path).unwrap();
                    assert!(store.text_builds().next().is_none());
                    sites = ensure(&mut store, checked);
                    continue;
                }
                // A commit adds a row, changes one and removes one, wherever
                // the build is.
                let site = &sites.sites[&plan.header.lineage][&QUERY];
                let row = |n: u32| {
                    let row = store.read(|s| s.get(relation, &id(n))).unwrap();
                    row.expect("the row is there")
                };
                let of = |k: u32| *live.iter().nth((k as usize * 611) % live.len()).unwrap();
                let removed = of(steps);
                let changed = (steps + 1..).map(&of).find(|&n| n != removed).unwrap();
                let (gone, before) = (row(removed), row(changed));
                let mut after = before.clone();
                after.fields.insert(
                    KEY.0,
                    Stored::text(&Text::from(format!("beta changed{steps}").as_str())),
                );
                let added = arrived(next, &indexes);
                store
                    .write(|w| {
                        w.upsert(relation, &added)?;
                        w.upsert(relation, &after)?;
                        w.delete(relation, &gone.id)?;
                        change(w, site, None, Some(&added))?;
                        change(w, site, Some(&before), Some(&after))?;
                        change(w, site, Some(&gone), None)
                    })
                    .unwrap();
                live.remove(&removed);
                live.insert(next);
                next += 1;
                if done {
                    break;
                }
            }
            assert!(!again, "the storage was erased at once");
            assert!(store.text_builds().next().is_none());
            let built = contents(&path);
            live.retain(|&n| shared(n));
            assert_eq!(built[0].len(), live.len(), "{case}");

            // The numbers follow the identifiers of the rows that were there
            // at the start, and then the arrival of the others.
            let db = rusqlite::Connection::open(&path).unwrap();
            let mut select = db.prepare("SELECT id FROM search_rows ORDER BY n").unwrap();
            let numbered = select.query_map([], |r| r.get::<_, [u8; 32]>(0)).unwrap();
            let numbered: Vec<_> = numbered.collect::<Result<_, _>>().unwrap();
            let mut expected: Vec<_> = live.range(..ROWS).map(|&n| id(n)).collect();
            expected.sort();
            expected.extend(live.range(ROWS..).map(|&n| id(n)));
            assert!(numbered == expected, "{case}");

            // The same index, built from the rows at once.
            let mut site = sites.sites[&plan.header.lineage][&QUERY].clone();
            store.clear_text_site(site.index.id).unwrap();
            let definition = Layout::Directory.definition(plan.header.lineage, hash, QUERY);
            build_directory_site(&mut store, relation, &mut site, &definition).unwrap();
            assert!(contents(&path) == built, "{case}");
        }
    }

    /// Two versions of a pattern in use would stop each other's builds.
    #[test]
    fn a_second_version_finishes_its_index_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let first = executable_hash(&plan).unwrap();
        let mut store = unindexed(&dir.path().join("db"), &plan, 1500);
        let checked = &mut Checked::default();
        let installed = checked.plan(&mut store, first).unwrap();
        let second = PlanHash([7; 32]);
        checked.plans.insert(second, installed);
        let mut ensure = |store: &mut Store, hash| {
            ExecSpaceCore::ensure_directory_text(store, &plan, hash, checked).unwrap()
        };
        ensure(&mut store, first);
        let waits = ExecSpaceCore::searches_in_build(&store, &plan, first);
        assert_eq!(waits, [(REL, vec![QUERY])].into());

        for hash in [second, first, second] {
            let sites = ensure(&mut store, hash);
            assert!(store.text_builds().next().is_none());
            let site = &sites.sites[&plan.header.lineage][&QUERY];
            let ready = store
                .read(|s| ExecSpaceCore::directory_site(s, &plan, hash, QUERY))
                .unwrap();
            assert_eq!(
                ready.map(|s| (s.index.id, s.scan_only)),
                Some((site.index.id, false))
            );
        }
    }

    /// A server of an earlier version can add rows while a build is stopped.
    /// The numbers that the build reserved are then too few.
    #[test]
    fn a_build_numbers_rows_that_were_added_while_it_was_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        let checked = &mut Checked::default();
        let mut store = unindexed(&path, &plan, 1500);
        ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, checked).unwrap();
        let count = |sql: &str| {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap()
        };
        while count("SELECT count(*) FROM search_rows") == 0 {
            assert!(!turn(&mut store, checked));
        }
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let indexes = store.indexes(relation).unwrap();
        for start in (1500..3000).step_by(500) {
            store
                .write(|w| {
                    (start..start + 500).try_for_each(|n| w.upsert(relation, &arrived(n, &indexes)))
                })
                .unwrap();
        }
        let checked = &mut Checked::default();
        let sites = ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, checked).unwrap();
        while !turn(&mut store, checked) {}
        assert!(store.text_builds().next().is_none());
        let site = &sites.sites[&plan.header.lineage][&QUERY];
        let built = store
            .read(|s| s.text_site(&Layout::Directory.definition(plan.header.lineage, hash, QUERY)));
        assert_eq!(built.unwrap(), Some(site.index.id));
        let expected: BTreeSet<Vec<u8>> = (0..3000)
            .filter(|&n| shared(n))
            .map(|n| arrived(n, &indexes).id.to_vec())
            .collect();
        let db = rusqlite::Connection::open(&path).unwrap();
        let mut members = db
            .prepare("SELECT id FROM search_members JOIN search_rows USING(n)")
            .unwrap();
        let members = members.query_map([], |r| r.get::<_, Vec<u8>>(0)).unwrap();
        let members: BTreeSet<Vec<u8>> = members.collect::<Result<_, _>>().unwrap();
        assert!(
            members == expected,
            "{} of {}",
            members.len(),
            expected.len()
        );

        // A row whose entries are missing could not be changed.
        for n in (0..3000).filter(|&n| shared(n)).step_by(7) {
            let before = arrived(n, &indexes);
            let before = store
                .read(|s| s.get(relation, &before.id))
                .unwrap()
                .unwrap();
            let mut after = before.clone();
            after
                .fields
                .insert(KEY.0, Stored::text(&Text::from("beta changed")));
            store
                .write(|w| {
                    w.upsert(relation, &after)?;
                    change(w, site, Some(&before), Some(&after))
                })
                .unwrap();
        }
    }

    #[test]
    fn a_row_leaves_an_index_that_is_built_beside_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let relation = key(&plan, REL);
        let mut store = unindexed(&path, &plan, 1500);
        let mut root = Site::new(&plan, &plan.queries[&QUERY], 0).unwrap();
        let definition = Layout::Root.definition(plan.header.lineage, hash, QUERY);
        assert!(prepare(&mut store, &root, &definition).unwrap());
        backfill(&mut store, relation, &root, &definition).unwrap();
        root = root.clone();
        let checked = &mut Checked::default();
        let sites = ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, checked).unwrap();
        let directory = &sites.sites[&plan.header.lineage][&QUERY];
        let count = |sql: &str| {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap()
        };
        let entries = format!(
            "SELECT count(*) FROM search_members WHERE idx={}",
            directory.index.id
        );
        while count(&entries) == 0 {
            assert!(!turn(&mut store, checked));
        }
        let mut rows = store.read(|s| s.scan_relation(relation)).unwrap();
        rows.retain(|row| row.partition == 0);
        let first = rows.iter().min_by_key(|row| row.id).unwrap();
        let last = rows.iter().max_by_key(|row| row.id).unwrap();
        for (row, order) in [(first, [directory, &root]), (last, [&root, directory])] {
            store
                .write(|w| {
                    w.delete(relation, &row.id)?;
                    order
                        .into_iter()
                        .try_for_each(|site| change(w, site, Some(row), None))
                })
                .unwrap();
        }
        assert_eq!(count("SELECT count(*) FROM search_rows"), 1498);
        while !turn(&mut store, checked) {}
        assert_eq!(count("SELECT count(*) FROM search_members"), 1498 + 1198);
        assert_eq!(count("SELECT count(*) FROM search_rows"), 1498);
    }

    /// Patterns number their relations on their own, so two lists can share a
    /// relation number, and with it the order of the identifiers.
    #[test]
    fn rows_are_numbered_between_the_numbers_of_a_long_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let mut store = unindexed(&path, &plan, 4096);
        // This makes the tables of the text indexes.
        let definition = Layout::Directory.definition(plan.header.lineage, hash, QUERY);
        store
            .write(|w| {
                let ordinal = w.directory_text_ordinal(&definition)?;
                let site = Site::new(&plan, &plan.queries[&QUERY], ordinal).unwrap();
                w.prepare_text_site(site.index, &definition)
            })
            .unwrap();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute(
            "INSERT INTO search_rows(relation, id)
             WITH RECURSIVE other(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM other LIMIT 100000)
             SELECT ?, randomblob(32) FROM other",
            [REL.0],
        )
        .unwrap();
        let checked = &mut Checked::default();
        let sites = ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, checked).unwrap();
        while !turn(&mut store, checked) {}
        let site = &sites.sites[&plan.header.lineage][&QUERY];
        let members: u32 = db
            .query_row(
                "SELECT count(*) FROM search_members WHERE idx = ?",
                [site.index.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(members, (0..4096).filter(|&n| shared(n)).count() as u32);
    }

    #[test]
    fn a_build_keeps_the_batch_size_that_fits_one_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let plan = search_plan();
        let mut store = unindexed(&dir.path().join("db"), &plan, 0);
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation).unwrap();
        let rows: Vec<Row> = (0..1024_u32)
            .map(|n| {
                let mut id = [0; 32];
                id[..4].copy_from_slice(&n.to_be_bytes());
                let mut row = empty(id, [0; 32], 0, &indexes);
                let value = format!("{n:04}{}", "x".repeat(16 * 1024));
                row.fields
                    .insert(KEY.0, Stored::text(&Text::from(value.as_str())));
                row
            })
            .collect();
        let before = store.wal_budget_rollbacks();
        Batches::default()
            .write(&mut store, &rows, |w, row| w.upsert(relation, row))
            .unwrap();
        let undone = store.wal_budget_rollbacks() - before;
        // Each row takes four pages or more, so at most 64 fit. Halving finds
        // the size once, and not again for each half of the rows.
        assert!((4..=6).contains(&undone), "{undone} were undone");
        let stored = store.read(|s| s.scan_relation(relation)).unwrap();
        assert_eq!(stored.len(), 1024);
    }

    /// The text of a row and not the number of rows reaches the bound here.
    #[test]
    fn a_few_long_texts_are_indexed_in_smaller_transactions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let relation = key(&plan, REL);
        let mut store = unindexed(&path, &plan, 0);
        let indexes = store.indexes(relation).unwrap();
        for n in 0..12_u8 {
            // Each word is new to the index.
            let words = (0..30_000).map(|word| format!("w{n:02}{word:05}"));
            let value = words.collect::<Vec<_>>().join(" ");
            let mut row = empty([n; 32], [0; 32], 0, &indexes);
            row.fields
                .insert(KEY.0, Stored::text(&Text::from(value.as_str())));
            store.write(|w| w.upsert(relation, &row)).unwrap();
        }
        let before = store.wal_budget_rollbacks();
        let hash = executable_hash(&plan).unwrap();
        let sites =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        assert!((1..=4).contains(&(store.wal_budget_rollbacks() - before)));
        assert!(!sites.sites[&plan.header.lineage][&QUERY].scan_only);
        assert_eq!(entries(&path)[1].len(), 12);
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    }

    #[test]
    fn interrupted_large_text_backfill_recovers_within_the_wal_bound() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(&path).unwrap();
        large_backfill(&mut store, &plan, 960);
        drop(store);
        for restart in 0..2 {
            let mut store = Store::open(&path).unwrap();
            let mut sites = Sites::new();
            install(&mut store, &assets, &mut sites, None).unwrap();
            assert_eq!(sites.is_empty(), restart == 0);
            if restart == 0 {
                drop(store);
                store = Store::open(&path).unwrap();
            }
            install(
                &mut store,
                &assets,
                &mut sites,
                Some((hash, &[QUERY].into())),
            )
            .unwrap();
            assert!(sites[&plan.header.lineage].contains_key(&QUERY));
            assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
            assert_matches_scan(&store, &plan, &sites[&plan.header.lineage], Some(1000));
        }
    }

    #[test]
    fn interrupted_root_reset_resumes_teardown_and_publishes_the_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(&path).unwrap();
        let site = large_backfill(&mut store, &plan, 1024);
        store
            .write(|w| w.publish_text_site(site.index, b"previous"))
            .unwrap();

        // Abort the first purge transaction after unpublication commits.
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TRIGGER interrupt_reset BEFORE DELETE ON search_00000000_data
             BEGIN SELECT RAISE(ABORT, 'interrupted reset'); END;",
        )
        .unwrap();
        let error = store.clear_text_site(site.index.id).unwrap_err();
        assert!(error.to_string().contains("interrupted reset"), "{error}");
        assert_eq!(store.read(|s| s.text_site(b"previous")).unwrap(), None);
        drop(store);
        db.execute_batch("DROP TRIGGER interrupt_reset").unwrap();
        drop(db);

        let mut store = Store::open(&path).unwrap();
        let mut sites = Sites::new();
        install(&mut store, &assets, &mut sites, None).unwrap();
        install(
            &mut store,
            &assets,
            &mut sites,
            Some((hash, &[QUERY].into())),
        )
        .unwrap();
        let replacement = Layout::Root.definition(plan.header.lineage, hash, QUERY);
        assert_eq!(
            store.read(|s| s.text_site(&replacement)).unwrap(),
            Some(site.index.id)
        );
        assert!(!sites[&plan.header.lineage][&QUERY].scan_only);
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
        assert_matches_scan(&store, &plan, &sites[&plan.header.lineage], Some(1000));
    }

    #[test]
    fn reused_root_ordinal_erases_oversized_postings_before_rebuilding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(&path).unwrap();
        let site = large_backfill(&mut store, &plan, 1024);
        store
            .write(|w| w.publish_text_site(site.index, b"previous"))
            .unwrap();
        // Secure deletion of the old postings exceeds one WAL transaction.
        assert!(matches!(
            store.write(|w| w.prepare_text_site(site.index, b"replacement")),
            Err(Error::WalBudgetExceeded)
        ));
        let mut sites = Sites::new();
        let queries = [QUERY].into();
        install(&mut store, &assets, &mut sites, None).unwrap();
        assert!(sites.is_empty());
        let db = rusqlite::Connection::open(&path).unwrap();
        for table in [
            "text_sites",
            "search_members",
            "search_parts",
            "search_term_stats",
            "search_00000000_docsize",
        ] {
            let remaining: usize = db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(remaining, 0, "{table}");
        }
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
        install(&mut store, &assets, &mut sites, Some((hash, &queries))).unwrap();
        let replacement = Layout::Root.definition(plan.header.lineage, hash, QUERY);
        assert_eq!(
            store.read(|s| s.text_site(&replacement)).unwrap(),
            Some(site.index.id)
        );
        assert_matches_scan(&store, &plan, &sites[&plan.header.lineage], Some(1000));
    }

    #[test]
    fn pre_lineage_large_published_text_site_rebuilds_within_wal_bound() {
        rebuild_published_site(None);
    }

    #[test]
    fn large_published_root_upgrades_stale_format_within_wal_bound() {
        rebuild_published_site(Some((2, commonfabric_core_store::search::sqlite_version())));
    }

    #[test]
    fn large_published_root_upgrades_stale_sqlite_within_wal_bound() {
        rebuild_published_site(Some((commonfabric_core_store::search::FORMAT, "3.44.0")));
    }

    fn rebuild_published_site(stale: Option<(i64, &str)>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let hash = executable_hash(&plan).unwrap();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = PlanAssets::load(&[file]).unwrap();
        let mut store = Store::open(&path).unwrap();
        let site = large_backfill(&mut store, &plan, 1024);
        let full = Layout::Root.definition(plan.header.lineage, hash, QUERY);
        let previous = if let Some((format, sqlite)) = stale {
            let mut bytes = plan.header.lineage.0.to_vec();
            bytes.extend(hash.0);
            bytes.extend(QUERY.0.to_le_bytes());
            bytes.extend(format.to_le_bytes());
            bytes.extend(sqlite.as_bytes());
            bytes
        } else {
            full[32..].to_vec()
        };
        store
            .write(|w| w.publish_text_site(site.index, &previous))
            .unwrap();
        drop(store);
        if let Some((format, sqlite)) = stale {
            let db = rusqlite::Connection::open(&path).unwrap();
            assert_eq!(
                db.execute(
                    "UPDATE search_formats SET format=?, sqlite=? WHERE idx=? AND ready=1",
                    rusqlite::params![format, sqlite, site.index.id],
                )
                .unwrap(),
                1
            );
        }
        let mut store = Store::open(&path).unwrap();
        let mut sites = Sites::new();
        let queries = [QUERY].into();
        install(&mut store, &assets, &mut sites, None).unwrap();
        assert!(store.wal_budget_rollbacks() > 0);
        assert!(sites.is_empty());
        drop(store);
        let mut store = Store::open(&path).unwrap();
        install(&mut store, &assets, &mut sites, Some((hash, &queries))).unwrap();
        assert_eq!(
            store.read(|s| s.text_site(&full)).unwrap(),
            Some(site.index.id)
        );
        assert!(sites[&plan.header.lineage].contains_key(&QUERY));
        assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
        assert_matches_scan(&store, &plan, &sites[&plan.header.lineage], Some(1000));
    }

    #[test]
    fn retired_text_site_scans_live_and_stops_accepting_postings_across_reopen() {
        use commonfabric_core_identity::SigningKey;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let plan = search_plan();
        let file = dir.path().join("search.plan");
        std::fs::write(&file, encode_executable(&plan).unwrap()).unwrap();
        let assets = Arc::new(PlanAssets::load(&[file]).unwrap());
        let actor = ActingSession {
            id: SessionId(1),
            principal: PrincipalId(SigningKey::from_seed(&[1; 32]).did().digest()),
        };
        let open = |store: &mut Store| {
            let seed = serde_json::from_value(serde_json::json!({
                "rows":[{"relation":0,"fields":{"0":"alpha"}}]
            }))
            .unwrap();
            let mut core = ExecSpaceCore::new(assets.clone(), vec![actor.principal], seed);
            core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
            core.open(store).unwrap();
            (core, LabelStore::open(store).unwrap())
        };
        let mut store = Store::open(&path).unwrap();
        store
            .set_member(
                commonfabric_core_store::members::Subject::Principal(actor.principal),
                Some(Role::Owner),
            )
            .unwrap();
        let (mut core, mut labels) = open(&mut store);
        let request = crate::exec_core::tests::scan_request(
            store.configured_instance(plan.header.lineage).unwrap(),
        );
        core.prepare_view(&mut store, &labels, actor, &request)
            .unwrap();
        let site = core.bindings.sites[&plan.header.lineage][&QUERY].clone();
        let subscribe =
            |core: &mut ExecSpaceCore, store: &mut Store, labels: &mut LabelStore, sub_id| {
                let mut request = request.clone();
                request.sub_id = sub_id;
                let sequencer = Sequencer::open(store, Default::default()).unwrap();
                let read = CoreRead {
                    worlds: &mut Worlds::default(),
                    sequencer: &sequencer,
                    labels,
                };
                match core.subscribe(read, actor, request).unwrap() {
                    ViewReply::Delivery(_) => core.bindings.peers[&actor.id]
                        .recipient
                        .views(sub_id)
                        .unwrap()[&(VIEW, 0)]
                        .rows
                        .clone(),
                    ViewReply::Refusal(reason) => {
                        panic!("Text subscription {sub_id} failed: {reason:?}")
                    }
                }
            };
        let expected = subscribe(&mut core, &mut store, &mut labels, 1);
        assert_eq!(expected.len(), 1);
        store.write(|w| w.unpublish_text_site(site.index)).unwrap();
        // Retirement can happen after preparation, with the site still cached.
        assert_eq!(subscribe(&mut core, &mut store, &mut labels, 2), expected);
        core.prepare_view(&mut store, &labels, actor, &request)
            .unwrap();
        assert!(core.bindings.sites[&plan.header.lineage][&QUERY].scan_only);
        drop(core);
        let db = rusqlite::Connection::open(&path).unwrap();
        let counts = || {
            db.query_row(
                "SELECT (SELECT count(*) FROM search_members WHERE idx=0),
                    (SELECT count(*) FROM sqlite_schema WHERE name GLOB 'search_00000000*')",
                [],
                |r| Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?)),
            )
            .unwrap()
        };
        let relation = key(&plan, REL);
        for id in [2, 3] {
            let mut row = empty([id; 32], [0; 32], 0, &store.indexes(relation).unwrap());
            row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
            store
                .write(|w| {
                    w.upsert(relation, &row)?;
                    change(w, &site, None, Some(&row))
                })
                .unwrap();
            assert_eq!(counts(), (0, 0));
            store.park().unwrap();
            store = Store::open(&path).unwrap();
        }
        assert_eq!(store.read(|s| s.scan_relation(relation)).unwrap().len(), 3);
        let (mut core, mut labels) = open(&mut store);
        core.prepare_view(&mut store, &labels, actor, &request)
            .unwrap();
        assert!(core.bindings.sites[&plan.header.lineage][&QUERY].scan_only);
        let after = subscribe(&mut core, &mut store, &mut labels, 1);
        assert_eq!(after.len(), 3);
        assert_eq!(counts(), (0, 0));
    }

    #[test]
    fn indexed_text_matches_recomputation_after_edits_and_reopen() {
        let plan = search_plan();
        let site = Site::new(&plan, &plan.queries[&QUERY], 0).unwrap();
        let sites = BTreeMap::from([(QUERY, site.clone())]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation).unwrap();
        store
            .write(|w| {
                w.prepare_text_site(site.index, b"test")?;
                w.publish_text_site(site.index, b"test")
            })
            .unwrap();
        for (id, value, class, hits) in [
            (1, "alphabet", 0, Some(1)),
            (2, "alpha alpha", 0, Some(2)),
            (3, "none", 0, Some(2)),
            (1, "new", 0, Some(1)),
            (3, "other", 1, None),
        ] {
            let mut row = empty([id; 32], [0; 32], 0, &indexes);
            row.fields
                .insert(KEY.0, Stored::Text(Text::from(value).index_key().to_vec()));
            row.field_labels.insert(KEY.0, class);
            store
                .write(|w| {
                    let old = w.get(relation, &row.id)?;
                    w.upsert(relation, &row)?;
                    change(w, &site, old.as_ref(), Some(&row))
                })
                .unwrap();
            drop(store);
            store = Store::open(&path).unwrap();
            assert_matches_scan(&store, &plan, &sites, hits);
        }
    }

    #[test]
    fn mounted_directory_search_ranks_all_authors_as_one_collection() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("mounted")).unwrap();
        let plan = search_plan();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation).unwrap();
        store
            .write(|w| {
                for (id, author) in [(1, 2), (2, 1)] {
                    let mut row = empty([id; 32], [author; 32], 0, &indexes);
                    row.occurrence = Some(u64::from(id).to_be_bytes().to_vec());
                    row.fields.insert(KEY.0, Stored::text(&Text::from("alpha")));
                    w.upsert(relation, &row)?;
                }
                Ok(())
            })
            .unwrap();
        let hash = executable_hash(&plan).unwrap();
        ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
            .unwrap();
        let site = store
            .read(|s| ExecSpaceCore::directory_site(s, &plan, hash, QUERY))
            .unwrap()
            .unwrap();
        let site = site.for_owners([[1; 32], [2; 32]].into());
        assert_matches_scan(&store, &plan, &[(QUERY, site)].into(), Some(2));
    }

    #[test]
    fn retired_text_search_streams_sparse_matches() {
        retired_search_parity(false);
    }

    #[test]
    fn retired_text_dense_any_keeps_rare_hits_and_the_newest_common_matches() {
        let mut plan = search_plan();
        plan.constants[0] = Constant::Value {
            ty: TypeId(1),
            value: Literal::String {
                value: "a b c d e f g h i j k l m n o p q r s t".into(),
            },
        };
        let Operator::TextSearch { mode, prefix, .. } =
            &mut plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator
        else {
            unreachable!()
        };
        *mode = TextMatch::Any;
        *prefix = false;
        // The newest rare hit leaves room for entry 39,999. Entry 39,998
        // would outrank it if the common-only cutoff were per term.
        check_retired_search(
            plan,
            50_000,
            |n| match n {
                0 | 49_999 => "a c",
                39_998 => "a a a b",
                39_999 => "a a",
                1..=20_000 => "a b",
                _ => "a",
            },
            Ok(1000),
        );
    }

    #[test]
    fn retired_text_window_selects_recent_entries_before_occurrence_ties() {
        retired_search_parity(true);
    }

    fn retired_search_parity(windowed: bool) {
        let mut plan = search_plan();
        let size = if windowed { 10_001u64 } else { 4097 };
        if windowed {
            plan.types.push(TypeDef::Int);
            plan.constants.push(Constant::Value {
                ty: TypeId(4),
                value: Literal::Int { value: 1 },
            });
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.nodes.push(QueryNode {
                row_type: ROW,
                operator: Operator::Window {
                    from: query.output.clone(),
                    spec: Window {
                        order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                            .into_iter()
                            .map(|column| OrderKey {
                                column,
                                direction: Direction::Ascending,
                            })
                            .collect(),
                        anchor: WindowAnchor::Start,
                        direction: Direction::Ascending,
                        offset: None,
                        count: QueryArgument::Constant {
                            id: ConstantId((plan.constants.len() - 1) as u32),
                        },
                    },
                },
            });
            query.output.node = NodeId(2);
        }
        let other = "x".repeat(2048);
        check_retired_search(
            plan,
            size,
            |n| {
                if windowed || n + 1 == size {
                    "alpha"
                } else {
                    &other
                }
            },
            Ok(1),
        );
    }

    #[test]
    fn oversized_text_terms_match_materialized_search() {
        let word = "a".repeat(32_751);
        for (target, prefix, mode, document) in [
            (word.clone(), false, TextMatch::All, word.clone()),
            (word.clone(), true, TextMatch::All, format!("{word}more")),
            (
                format!("tail {word}"),
                false,
                TextMatch::All,
                format!("{word} tail"),
            ),
            (
                format!("{word} missing"),
                true,
                TextMatch::Any,
                word.clone(),
            ),
        ] {
            let mut plan = search_plan();
            plan.constants[0] = Constant::Value {
                ty: TypeId(1),
                value: Literal::String {
                    value: target.as_str().into(),
                },
            };
            let Operator::TextSearch {
                prefix: p, mode: m, ..
            } = &mut plan.queries.get_mut(&QUERY).unwrap().nodes[1].operator
            else {
                unreachable!()
            };
            *p = prefix;
            *m = mode;
            check_retired_search(plan, 1, |_| &document, Ok(1));
        }
    }

    #[test]
    fn oversized_directory_text_page_requests_a_complete_projection() {
        use commonfabric_core_exec::eval::postings::Page;

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("db")).unwrap();
        let mut plan = search_plan();
        let word = Text::from("a".repeat(32_751).as_str());
        plan.constants[0] = Constant::Value {
            ty: TypeId(1),
            value: Literal::String {
                value: word.clone(),
            },
        };
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let hash = executable_hash(&plan).unwrap();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let mut row = empty([1; 32], [2; 32], 0, &store.indexes(relation).unwrap());
        row.fields.insert(KEY.0, Stored::text(&word));
        store.write(|w| w.upsert(relation, &row)).unwrap();
        let installed =
            ExecSpaceCore::ensure_directory_text(&mut store, &plan, hash, &mut Checked::default())
                .unwrap();
        store
            .read(|snapshot| {
                let mut dictionary = LabelDictionary::new();
                let classes = BTreeMap::new();
                let first = baseline(&plan);
                let world =
                    client::materialize(&first.policy, &plan, [], &mut dictionary, &classes)
                        .unwrap();
                let (session, _) = first
                    .policy
                    .session(&first.session, 0, &dictionary)
                    .unwrap();
                let identity = SpaceIdentity::new(&[9; 32]);
                let bindings = BTreeMap::new();
                let authority = BTreeMap::new();
                let evaluator = Evaluator::new(
                    &verified, &world, &session, &identity, &bindings, &authority,
                );
                let postings = Postings {
                    snapshot,
                    sites: &installed.sites[&plan.header.lineage],
                    classes: &classes,
                    expired: &Default::default(),
                };
                let page = Page {
                    owner: &row.owner,
                    after: None,
                    count: 1,
                    reference: false,
                };
                assert!(
                    evaluator
                        .prepare_search(&postings, QUERY, &[], page, &mut dictionary)
                        .unwrap()
                        .is_none()
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn retired_text_nonmatches_reject_invalid_weights() {
        for weight in [0.0, -1.0] {
            let mut plan = search_plan();
            let IndexDef::Text { fields, .. } = plan
                .relations
                .get_mut(&REL)
                .unwrap()
                .indexes
                .get_mut(&SearchIndexId(0))
                .unwrap()
            else {
                unreachable!()
            };
            fields[0].weight = Number::new(weight);
            check_retired_search(
                plan.clone(),
                1,
                |_| "other",
                Err(commonfabric_core_exec::Refusal::InvalidInput),
            );
            check_retired_search(plan.clone(), 0, |_| "other", Ok(0));
            plan.constants[0] = Constant::Value {
                ty: TypeId(1),
                value: Literal::String { value: "".into() },
            };
            check_retired_search(plan, 1, |_| "other", Ok(0));
        }
    }

    fn check_retired_search<'a>(
        plan: ExecutablePlan,
        size: u64,
        word: impl Fn(u64) -> &'a str,
        expected_count: Result<usize, commonfabric_core_exec::Refusal>,
    ) {
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        let relation = key(&plan, REL);
        let indexes = store.indexes(relation).unwrap();
        let site = Site::new(&plan, &plan.queries[&QUERY], 0).unwrap();
        let hash = executable_hash(&plan).unwrap();
        let bytes = Layout::Root.definition(plan.header.lineage, hash, QUERY);
        store
            .write(|w| {
                w.prepare_text_site(site.index, &bytes)?;
                w.publish_text_site(site.index, &bytes)
            })
            .unwrap();
        for start in (0..size).step_by(128) {
            store
                .write(|w| {
                    for n in start..size.min(start + 128) {
                        let mut id = [0; 32];
                        id[..8].copy_from_slice(&n.to_be_bytes());
                        let mut row = empty(id, [0; 32], 0, &indexes);
                        row.occurrence = Some((size - n).to_be_bytes().to_vec());
                        row.fields.insert(KEY.0, Stored::text(&Text::from(word(n))));
                        w.upsert(relation, &row)?;
                        change(w, &site, None, Some(&row))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let cached = [(QUERY, site.clone())].into();
        let read = |store: &Store, expired: &BTreeSet<RelationId>| {
            store
                .read(|snapshot| {
                    let rows =
                        snapshot
                            .scan_relation(relation)?
                            .into_iter()
                            .map(|row| ConfirmedRow {
                                relation: REL,
                                row: row.into(),
                            });
                    let mut dictionary = LabelDictionary::new();
                    let classes = BTreeMap::new();
                    let first = baseline(&plan);
                    let world =
                        client::materialize(&first.policy, &plan, rows, &mut dictionary, &classes)
                            .unwrap();
                    let (session, _) = first
                        .policy
                        .session(&first.session, 0, &dictionary)
                        .unwrap();
                    let identity = SpaceIdentity::new(&[9; 32]);
                    let bindings = BTreeMap::new();
                    let authority = BTreeMap::new();
                    let ready = ready_sites(snapshot, plan.header.lineage, hash, &cached)?;
                    let postings = Postings {
                        snapshot,
                        sites: &ready,
                        classes: &classes,
                        expired,
                    };
                    let mut evaluator = Evaluator::new(
                        &verified, &world, &session, &identity, &bindings, &authority,
                    );
                    let mut evaluate = |source| {
                        evaluator.postings = source;
                        evaluator
                            .query(
                                QUERY,
                                &[],
                                &mut dictionary,
                                16_777_216,
                                &mut EvalCounters::default(),
                            )
                            .map(|output| output.rows.into_iter().map(|r| r.id).collect::<Vec<_>>())
                    };
                    let actual = evaluate(Some(&postings));
                    if size <= 1 {
                        assert_eq!(actual, evaluate(None));
                    }
                    Ok(actual)
                })
                .unwrap()
        };
        let expected = read(&store, &Default::default());
        assert_eq!(
            expected.as_ref().map(Vec::len),
            expected_count.as_ref().copied()
        );
        store.write(|w| w.unpublish_text_site(site.index)).unwrap();
        store.park().unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(read(&store, &Default::default()), expected);
        assert_eq!(read(&store, &[REL].into()), expected);
    }

    pub(crate) fn assert_matches_scan(
        store: &Store,
        plan: &ExecutablePlan,
        sites: &BTreeMap<QueryId, Site>,
        count: Option<usize>,
    ) {
        let verified = commonfabric_core_verify::verify_plan(plan).unwrap();
        let relation = key(plan, REL);
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let rows = snapshot
                    .scan_relation(relation)?
                    .into_iter()
                    .map(|row| ConfirmedRow {
                        relation: REL,
                        row: row.into(),
                    });
                let mut dictionary = LabelDictionary::new();
                let classes = BTreeMap::from([(1, dictionary.intern(private("other")).unwrap())]);
                let first = baseline(plan);
                let world =
                    client::materialize(&first.policy, plan, rows, &mut dictionary, &classes)
                        .unwrap();
                let (session, display) = first
                    .policy
                    .session(&first.session, 0, &dictionary)
                    .unwrap();
                let identity = SpaceIdentity::new(&[9; 32]);
                let bindings = BTreeMap::new();
                let authority = BTreeMap::new();
                let postings = Postings {
                    snapshot,
                    sites,
                    classes: &classes,
                    expired: &Default::default(),
                };
                let mut retired = sites.clone();
                retired.get_mut(&QUERY).unwrap().scan_only = true;
                let fallback = Postings {
                    sites: &retired,
                    ..postings
                };
                let mut read = |source: Option<&Postings>| {
                    let mut evaluator = Evaluator::new(
                        &verified, &world, &session, &identity, &bindings, &authority,
                    );
                    evaluator.postings = source;
                    let mut counters = EvalCounters::default();
                    let output = evaluator.query(
                        QUERY,
                        &[],
                        &mut dictionary,
                        100_000 * count.unwrap_or(1) as u64,
                        &mut counters,
                    );
                    if source.is_some_and(|p| !p.sites[&QUERY].scan_only) {
                        assert_eq!(counters.rows_scanned, 0);
                    }
                    if let Some(n) = count {
                        assert_eq!(output.as_ref().unwrap().rows.len(), n);
                    }
                    views::pack(&evaluator, &display, VIEW, &output?, &mut dictionary)
                };
                let expected = read(None);
                assert_eq!(expected.is_ok(), count.is_some());
                assert_eq!(read(Some(&postings)), expected);
                assert_eq!(read(Some(&fallback)), expected);
                Ok(())
            })
            .unwrap();
    }
}
