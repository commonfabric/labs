// File-backed fixture shared by native engine runs.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    fmt::{Debug, Write as _},
    fs::{self, File},
    io::Write as _,
    num::NonZeroU64,
};

use commonfabric_core_abi::outcome::{Disposition, Reason, ReasonClass, ReceivedReason};
use commonfabric_core_ir::{
    identity::{Cause, Id, SpaceIdentity, mint},
    plan::{
        ContextValue, FieldId, HandlerId, RelationId, SiteId, Text, encode_executable,
        executable_hash,
    },
};
use commonfabric_core_kernel::{
    Atom, Clearance, FactoredLabel, Label, LabelDictionary, TimedLabel, join_labels, make_principal,
};
use commonfabric_core_store::{
    LabelClassId,
    binding::{Error as StoreError, Row, RowLabels, Store, Window as IndexWindow},
    events::{Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId},
    labels::{Grant, LabelStore},
    log::{EventOutcome, LoggedArgument, RefusalReason, read_batch},
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{
        BatchOptions, EventOverlay, OverlayView, QueuedEvent, RowWrites, Sequencer, SequencerState,
    },
};
use commonfabric_core_verify::InstalledPlan;
use commonfabric_core_workloads::lunch_poll::*;
use engine::{
    Change, Datum, Destination, Reference, Row as ReferenceRow, RowKey, Run, RunFault, Value,
    Visible, VisibleRun, World, WritePolicy,
};
use rusqlite::{Connection, OpenFlags};

use super::plan::*;

const RELATIONS: [RelationId; 4] = [PROFILES, OPTIONS, VOTES, CONTROL];
const BUDGET: u64 = 50_000;

fn backend(error: impl Debug) -> SubjectError {
    SubjectError::Backend(format!("{error:?}"))
}

fn facts() -> [Atom; 2] {
    [
        Atom::Service("lunch-poll/restricted".into()),
        Atom::Service("lunch-poll/roster".into()),
    ]
}

fn fixture_id(relation: RelationId, ordinal: u64) -> Id {
    mint(
        &identity(),
        &Cause::Created {
            ingress: 0,
            site: SiteId([relation.0 as u8; 32]),
            ordinal,
        },
    )
}

fn identity() -> SpaceIdentity {
    SpaceIdentity::new(&[17; 32])
}

fn id_from_bytes(bytes: &[u8; 32]) -> Id {
    let mut text = String::from("cfrow1:");
    for byte in bytes {
        write!(&mut text, "{byte:02x}").unwrap();
    }
    text.parse().unwrap()
}

fn profile_id(viewer: Viewer) -> Id {
    Id::from_bytes(signing_key(viewer).did().digest())
}

fn signing_key(viewer: Viewer) -> commonfabric_core_identity::SigningKey {
    commonfabric_core_identity::SigningKey::from_seed(&[viewer.0; 32])
}

fn option_id(option: OptionId) -> Id {
    fixture_id(OPTIONS, option.0.into())
}

fn grant_id(viewer: Viewer, generation: i64, atom: usize) -> [u8; 32] {
    *mint(
        &identity(),
        &Cause::Created {
            ingress: generation as u64,
            site: SiteId([27; 32]),
            ordinal: u64::from(viewer.0) * 2 + atom as u64,
        },
    )
    .as_bytes()
}

fn int(row: &Row, field: FieldId) -> i64 {
    let Stored::Int(value) = row.fields[&field.0] else {
        unreachable!()
    };
    value
}

fn boolean(row: &Row, field: FieldId) -> bool {
    let Stored::Bool(value) = row.fields[&field.0] else {
        unreachable!()
    };
    value
}

fn text(value: &Text) -> String {
    String::from_utf16(&value.to_utf16()).unwrap()
}

fn string(value: &str) -> Text {
    Text::from_utf16(&value.encode_utf16().collect::<Vec<_>>())
}

fn color_code(color: Color) -> i64 {
    match color {
        Color::Green => 1,
        Color::Yellow => 2,
        Color::Red => 3,
    }
}

fn color(value: i64) -> Color {
    match value {
        1 => Color::Green,
        2 => Color::Yellow,
        3 => Color::Red,
        _ => unreachable!(),
    }
}

fn row(
    id: Id,
    viewer: Viewer,
    class: LabelClassId,
    fields: impl IntoIterator<Item = (FieldId, Stored)>,
) -> Row {
    let fields: BTreeMap<_, _> = fields
        .into_iter()
        .map(|(key, value)| (key.0, value))
        .collect();
    let field_labels = fields.keys().map(|&id| (id, class)).collect();
    let mut visibility = BTreeMap::from([(Index::Owner, class)]);
    for (&field, value) in &fields {
        if matches!(value, Stored::Ref(_)) {
            visibility.insert(Index::Inverse(field), class);
        }
    }
    Row {
        id: *id.as_bytes(),
        partition: 0,
        owner: *profile_id(viewer).as_bytes(),
        issuer: None,
        labels: RowLabels {
            declared: 0,
            derived: class,
            integrity: 0,
            existence: class,
            link: class,
        },
        expiry: None,
        version: 0,
        occurrence: None,
        visibility,
        reference_labels: Default::default(),
        fields,
        field_labels,
    }
}

fn record_grant(
    tx: &mut commonfabric_core_store::labels::LabelWriteTx<'_, '_>,
    viewer: Viewer,
    version: i64,
) -> commonfabric_core_store::labels::Result<()> {
    for (index, grantee) in facts().into_iter().enumerate() {
        tx.record_grant(Grant {
            id: grant_id(viewer, version, index),
            kind: "lunch-poll".into(),
            resource: [31; 32],
            grantee,
            deadline: None,
        })?;
    }
    Ok(())
}

fn option_row(option: OptionId, title: &str, actor: Viewer, class: LabelClassId) -> Row {
    row(
        option_id(option),
        actor,
        class,
        [
            (OPTION, Stored::Int(option.0.into())),
            (TITLE, Stored::text(&string(title))),
        ],
    )
}

#[derive(Default)]
struct Subscriber {
    tally: bool,
    marks: bool,
    view: View,
    deliveries: Vec<View>,
}

pub struct ReferenceSubject {
    dir: tempfile::TempDir,
    store: Option<Store>,
    plan: Option<InstalledPlan>,
    subscribers: BTreeMap<Viewer, Subscriber>,
    restricted_class: LabelClassId,
    journal_bound: u64,
    reopen_after_seed: bool,
    restart_wal: bool,
    tally_evals: u64,
}

impl ReferenceSubject {
    pub fn new() -> Result<Self, SubjectError> {
        let dir = tempfile::tempdir().map_err(backend)?;
        let mut store = Store::open(dir.path().join("lunch.sqlite")).map_err(backend)?;
        let mut labels = LabelStore::open(&store).map_err(backend)?;
        let [first, second] = facts().map(|atom| Label {
            confidentiality: vec![vec![atom]],
            ..Label::default()
        });
        let restricted = join_labels(&first, &second);
        let restricted_class = labels
            .write(&mut store, |tx| {
                tx.intern_class(first)?;
                tx.intern_class(second)?;
                tx.intern_class(restricted)
            })
            .map_err(backend)?;
        Ok(Self {
            dir,
            store: Some(store),
            plan: None,
            subscribers: BTreeMap::new(),
            restricted_class,
            journal_bound: 0,
            reopen_after_seed: false,
            restart_wal: false,
            tally_evals: 0,
        })
    }

    pub fn reopened_fixture(mut self) -> Self {
        self.reopen_after_seed = true;
        self
    }

    /// Finishes a checkpoint between the sequencer's epoch claim and each
    /// turn's commit, so that the commit restarts the WAL.
    pub fn restarting_wal(mut self) -> Self {
        self.restart_wal = true;
        self
    }

    fn store(&self) -> &Store {
        self.store.as_ref().expect("opened store")
    }

    fn key(&self, relation: RelationId) -> RelationKey {
        let plan = self.plan.as_ref().expect("seeded plan").verified();
        RelationKey {
            lineage: plan.executable().header.lineage,
            relation,
        }
    }

    fn snapshot(&self) -> Result<Snapshot, SubjectError> {
        snapshot(self.store(), self.key(PROFILES).lineage)
    }

    fn grant(
        &mut self,
        request: &Request,
        viewer: Viewer,
        active: bool,
    ) -> Result<Commit, SubjectError> {
        let snapshot = self.snapshot()?;
        if snapshot.host() != request.session {
            return Ok(Commit {
                receipts: vec![receipt(
                    Outcome::Refused(ReceivedReason::plain(ReasonClass::Label)),
                    None,
                )],
                ..Default::default()
            });
        }
        let key = self.key(PROFILES);
        let mut profile = snapshot
            .profile(viewer)
            .ok_or_else(|| backend("grant profile missing"))?
            .clone();
        let version = int(&profile, GRANT_VERSION);
        let mut labels = LabelStore::open(self.store()).map_err(backend)?;
        let granted = (0..2).all(|index| labels.grant(&grant_id(viewer, version, index)).is_some());
        let mut result = Commit {
            receipts: vec![receipt(Outcome::Accepted, None)],
            ..Default::default()
        };
        if active == granted {
            return Ok(result);
        }
        let store = self.store.as_mut().unwrap();
        store.take_work();
        labels
            .write(store, |tx| {
                if active {
                    let version = version + 1;
                    record_grant(tx, viewer, version)?;
                    profile.fields.insert(GRANT_VERSION.0, Stored::Int(version));
                    tx.upsert_row(key, &profile)?;
                } else if version > 0 {
                    for index in 0..2 {
                        tx.record_revocation(grant_id(viewer, version, index))?;
                    }
                }
                Ok(())
            })
            .map_err(backend)?;
        let work = store.take_work();
        result.transactions = work.transactions;
        result.syncs = work.syncs;
        result.rows_written = work.rows_written;
        self.publish()?;
        Ok(result)
    }

    fn instance(&self) -> Result<[u8; 32], SubjectError> {
        let id = self
            .store()
            .configured_instance(self.key(PROFILES).lineage)
            .map_err(backend)?;
        Ok(*id.as_bytes())
    }

    fn perform(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        if requests.is_empty() {
            return Ok(Commit::default());
        }
        let snapshot = self.snapshot()?;
        let labels = LabelStore::open(self.store()).map_err(backend)?;
        let instance = self.instance()?;
        let store = self.store.take().unwrap();
        store.take_work();
        let mut journal = File::options()
            .create(true)
            .append(true)
            .open(self.dir.path().join("ingress.journal"))
            .map_err(backend)?;
        let config = AdmissionConfig {
            block_size: NonZeroU64::new(requests.len() as u64).unwrap(),
            ..Default::default()
        };
        let mut admission = EventAdmission::open(store, config, self.journal_bound, |bound| {
            journal.write_all(&bound.to_le_bytes())?;
            journal.sync_all()?;
            self.journal_bound = bound;
            Ok(())
        })
        .map_err(backend)?;

        let plan = self.plan.as_ref().expect("seeded plan").verified();
        let hash = plan.hash().0;
        let mut queued = Vec::new();
        let mut by_ingress = BTreeMap::new();
        let mut input_order = Vec::new();
        let mut recorded = BTreeMap::new();
        for request in requests {
            let target = EventTarget {
                instance,
                handler: handler(&request.action),
                owning_row: None,
            };
            let retry_key = request.retry_key.map(|key| key.to_le_bytes().to_vec());
            match admission
                .admit(
                    PrincipalId(*profile_id(request.session).as_bytes()),
                    target,
                    retry_key.clone(),
                    request.at * 1000,
                    request.at * 1000,
                )
                .map_err(backend)?
            {
                Admission::New(event) => {
                    let ingress = event.ingress();
                    input_order.push(ingress);
                    by_ingress.insert(ingress, request);
                    // QueuedEvent takes the wire target. EventAdmission takes the
                    // typed form of the same space-wide (instance, handler) target.
                    let mut wire_target = target.instance.to_vec();
                    wire_target.extend(target.handler.to_le_bytes());
                    queued.push(QueuedEvent {
                        ingress,
                        principal: event.principal().0,
                        target: wire_target,
                        retry_key,
                        plan_hash: hash,
                        arguments: request
                            .named_principal
                            .map(|viewer| LoggedArgument {
                                value: profile_id(viewer).as_bytes().to_vec(),
                                label: 0,
                            })
                            .into_iter()
                            .collect(),
                        evidence: None,
                        admitted_at_ms: request.at * 1000,
                        random_seed: [0; 32],
                        provenance: None,
                    });
                }
                Admission::Redelivery { ingress, outcome } => {
                    input_order.push(ingress);
                    recorded.insert(ingress, EventOutcome::decode(&outcome).map_err(backend)?);
                }
                Admission::InFlight { ingress } => input_order.push(ingress),
                other => return Err(backend(other)),
            }
        }
        let mut store = admission.into_store();
        let mut result = Commit::default();
        if !queued.is_empty() {
            let lineage = plan.executable().header.lineage;
            let mut candidates: BTreeSet<_> = snapshot.rows.keys().copied().collect();
            let mut run = |event: &QueuedEvent, overlay: &mut OverlayView<'_>| {
                let mut rows = BTreeMap::new();
                for &(relation, id) in &candidates {
                    let key = RelationKey { lineage, relation };
                    if let Some(row) = overlay.get(key, &id)? {
                        rows.insert((relation, id), row);
                    }
                }
                let snapshot = Snapshot { rows };
                let admission = snapshot
                    .admission(&event.principal, &event.arguments)
                    .map_err(|_| StoreError::Format("Invalid Lunch Poll admission"))?;
                let request = Request {
                    session: admission.actor,
                    named_principal: admission.named_principal,
                    ..by_ingress[&event.ingress].clone()
                };
                let (reply, edits) = execute(
                    plan.executable(),
                    &labels,
                    self.restricted_class,
                    &snapshot,
                    &request,
                    event.ingress,
                    &mut result.visible_runs,
                )
                .map_err(|error| {
                    eprintln!("Reference Lunch Poll event {request:?}: {error:?}");
                    StoreError::Format("Reference Lunch Poll execution failed")
                })?;
                let mut output = EventOverlay::new(encode_receipt(&reply));
                candidates.extend(
                    edits
                        .upserts
                        .iter()
                        .map(|(key, row)| (key.relation, row.id)),
                );
                output.upserts = edits.upserts;
                output.deletes = edits.deletes;
                Ok(output)
            };

            let mut state =
                SequencerState::open(&mut store, Default::default()).map_err(backend)?;
            if self.restart_wal {
                store.backfill_wal().map_err(backend)?;
            }
            store.take_work();
            let mut sequencer = Sequencer::resume(&mut store, &mut state);
            let batch = sequencer
                .submit(queued, &mut run, BatchOptions::default())
                .map_err(backend)?;
            measure(&sequencer, &batch, &snapshot, &mut result)?;
            if self.restart_wal {
                assert_eq!(
                    (result.transactions, result.syncs),
                    (1, 2),
                    "a commit that restarts the WAL syncs the header and its frames"
                );
            }
            recorded.extend(batch.outcomes);
        } else {
            let work = store.take_work();
            result.transactions = work.transactions;
            result.syncs = work.syncs;
            result.rows_written = work.rows_written;
        }
        result.receipts = input_order
            .iter()
            .map(|ingress| decode_receipt(&recorded[ingress]))
            .collect();
        self.store = Some(store);
        if result.batch_records > 0 {
            self.publish()?;
        }
        Ok(result)
    }

    fn publish(&mut self) -> Result<(), SubjectError> {
        if self.subscribers.is_empty() {
            return Ok(());
        }
        let snapshot = self.snapshot()?;
        let labels = LabelStore::open(self.store()).map_err(backend)?;
        project(
            self.plan.as_ref().unwrap().verified().executable(),
            &labels,
            &snapshot,
            self.restricted_class,
            &mut self.subscribers,
            &mut self.tally_evals,
        )
    }
}

impl LunchPollSubject for ReferenceSubject {
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError> {
        let executable = executable(seed.tally_window);
        let hash = executable_hash(&executable).map_err(backend)?;
        let plan = InstalledPlan::install(&encode_executable(&executable).map_err(backend)?, hash)
            .map_err(backend)?;
        self.store
            .as_mut()
            .unwrap()
            .install_plan(plan.verified().executable())
            .map_err(backend)?;
        self.plan = Some(plan);
        self.tally_evals = 0;
        let class = self.restricted_class;
        let profiles = self.key(PROFILES);
        let control = self.key(CONTROL);
        let options = self.key(OPTIONS);
        let mut labels = LabelStore::open(self.store()).map_err(backend)?;
        labels
            .write(self.store.as_mut().unwrap(), |tx| {
                for profile in seed.profiles {
                    let viewer = profile.viewer;
                    let mut row = row(
                        profile_id(viewer),
                        viewer,
                        0,
                        [
                            (VOTER, Stored::Int(viewer.0.into())),
                            (JOINED, Stored::Bool(profile.joined)),
                            (SECRET, Stored::Int(profile.hidden_field)),
                            (
                                GRANT_VERSION,
                                Stored::Int(i64::from(profile.restricted_grant)),
                            ),
                        ],
                    );
                    row.field_labels.insert(SECRET.0, class);
                    tx.upsert_row(profiles, &row)?;
                    if profile.restricted_grant {
                        record_grant(tx, viewer, 1)?;
                    }
                }
                for option in seed.options {
                    let class = if option.restricted { class } else { 0 };
                    tx.upsert_row(
                        options,
                        &option_row(option.id, option.title, seed.host, class),
                    )?;
                }
                tx.upsert_row(
                    control,
                    &row(
                        fixture_id(CONTROL, 0),
                        seed.host,
                        0,
                        [
                            (HOST, Stored::Int(seed.host.0.into())),
                            (DAY, Stored::Int(0)),
                        ],
                    ),
                )
            })
            .map_err(backend)?;
        if self.reopen_after_seed {
            self.reopen_from_disk()?;
        }
        Ok(())
    }

    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        if let [request] = requests
            && let Action::Grant { viewer, active } = request.action
        {
            return self.grant(request, viewer, active);
        }
        self.perform(requests)
    }

    fn subscribe_tally(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.subscribers.entry(viewer).or_default().tally = true;
        self.publish()
    }

    fn subscribe_own_mark(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.subscribers.entry(viewer).or_default().marks = true;
        self.publish()
    }

    fn unsubscribe(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.subscribers.remove(&viewer);
        Ok(())
    }

    fn reopen_from_disk(&mut self) -> Result<(), SubjectError> {
        drop(self.store.take());
        self.journal_bound = match fs::read(self.dir.path().join("ingress.journal")) {
            Ok(journal) => journal
                .as_chunks::<8>()
                .0
                .last()
                .map_or(0, |bound| u64::from_le_bytes(*bound)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => return Err(backend(error)),
        };
        self.store = Some(Store::open(self.dir.path().join("lunch.sqlite")).map_err(backend)?);
        self.publish()
    }

    fn read_observations(&mut self, viewer: Viewer) -> Result<Observations, SubjectError> {
        let subscriber = self
            .subscribers
            .get_mut(&viewer)
            .ok_or_else(|| backend("subscriber missing"))?;
        Ok(Observations {
            view: subscriber.view.clone(),
            deliveries: std::mem::take(&mut subscriber.deliveries),
        })
    }

    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        let snapshot = self.snapshot()?;
        let labels = LabelStore::open(self.store()).map_err(backend)?;
        durable(&snapshot, &labels)
    }
    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError> {
        let labels = LabelStore::open(self.store()).map_err(backend)?;
        Ok((0..)
            .map_while(|id| labels.class_shape(id).cloned())
            .collect())
    }

    fn tally_eval_count(&mut self) -> Result<u64, SubjectError> {
        Ok(self.tally_evals)
    }
}

fn resolve_class(labels: &LabelStore, class: LabelClassId) -> Result<FactoredLabel, SubjectError> {
    labels
        .class_shape(class)
        .cloned()
        .ok_or_else(|| backend(("label missing", class)))
}

struct Snapshot {
    rows: BTreeMap<(RelationId, [u8; 32]), Row>,
}

impl Snapshot {
    fn viewer(&self, principal: &[u8; 32]) -> Result<Viewer, SubjectError> {
        self.rows
            .get(&(PROFILES, *principal))
            .map(|row| Viewer(int(row, VOTER) as u8))
            .ok_or_else(|| backend("principal has no fixture profile"))
    }

    fn admission(
        &self,
        principal: &[u8; 32],
        arguments: &[LoggedArgument],
    ) -> Result<AdmissionAudit, SubjectError> {
        let named_principal = match arguments {
            [] => None,
            [argument] => {
                Some(self.viewer(argument.value.as_slice().try_into().map_err(backend)?)?)
            }
            _ => return Err(backend("unexpected Lunch Poll arguments")),
        };
        Ok(AdmissionAudit {
            actor: self.viewer(principal)?,
            named_principal,
        })
    }

    fn relation(&self, relation: RelationId) -> impl Iterator<Item = &Row> {
        self.rows
            .range((relation, [0; 32])..=(relation, [255; 32]))
            .map(|(_, row)| row)
    }

    fn profile(&self, viewer: Viewer) -> Option<&Row> {
        self.rows.get(&(PROFILES, *profile_id(viewer).as_bytes()))
    }

    fn option(&self, option: OptionId) -> Option<&Row> {
        self.rows.get(&(OPTIONS, *option_id(option).as_bytes()))
    }

    fn control(&self) -> &Row {
        &self.rows[&(CONTROL, *fixture_id(CONTROL, 0).as_bytes())]
    }

    fn host(&self) -> Viewer {
        Viewer(int(self.control(), HOST) as u8)
    }

    fn clearance(&self, labels: &LabelStore, viewer: Viewer, now: i64) -> Clearance {
        let generation = self
            .profile(viewer)
            .map_or(0, |row| int(row, GRANT_VERSION));
        let active: Vec<_> = (0..2)
            .filter_map(|index| labels.grant(&grant_id(viewer, generation, index)))
            .map(|grant| grant.grantee.clone())
            .collect();
        Clearance::new(
            &make_principal(now as u64, &active),
            &[],
            labels.position(),
            None,
        )
    }
}

struct Interpreter<'a> {
    plan: &'a commonfabric_core_ir::plan::ExecutablePlan,
    durable: &'a LabelStore,
    labels: LabelDictionary,
    ids: BTreeMap<LabelClassId, TimedLabel>,
    clearance: Clearance,
    world: World,
}

impl<'a> Interpreter<'a> {
    fn new(
        plan: &'a commonfabric_core_ir::plan::ExecutablePlan,
        durable: &'a LabelStore,
        clearance: Clearance,
    ) -> Self {
        let mut labels = LabelDictionary::new();
        labels.advance_positions(durable.position()).unwrap();
        let low = labels.public();
        let mut world = World::default();
        for (&relation, def) in &plan.relations {
            world.existence.insert(relation, low.clone());
            world.existence_ceilings.insert(relation, low.clone());
            for &field in def.fields.keys() {
                world.field_labels.insert((relation, field), low.clone());
            }
        }
        Self {
            plan,
            durable,
            labels,
            ids: BTreeMap::from([(0, low)]),
            clearance,
            world,
        }
    }

    fn label(&mut self, class: LabelClassId) -> TimedLabel {
        self.ids
            .entry(class)
            .or_insert_with(|| {
                let shape = self.durable.class_shape(class).expect("durable label");
                self.labels.intern(shape.clone()).expect("valid label")
            })
            .clone()
    }

    fn insert(&mut self, relation: RelationId, row: &Row) {
        let existence = self.label(row.labels.existence);
        let fields = row
            .fields
            .iter()
            .map(|(&field, value)| {
                let value = match value {
                    Stored::Opaque(key) => Value::Principal(Text::from_index_key(key).unwrap()),
                    Stored::Int(value) => Value::Int(*value),
                    Stored::Bool(value) => Value::Bool(*value),
                    Stored::Text(value) => Value::Text(Text::from_index_key(value).unwrap()),
                    Stored::Ref(id) => Value::Reference(Reference::Row(RowKey {
                        relation: PROFILES,
                        id: id_from_bytes(id),
                    })),
                    _ => unreachable!("fixture value"),
                };
                let label = self.label(
                    row.field_labels
                        .get(&field)
                        .copied()
                        .unwrap_or(row.labels.derived),
                );
                (FieldId(field), Datum::new(value, label))
            })
            .collect();
        self.world.rows.insert(
            RowKey {
                relation,
                id: id_from_bytes(&row.id),
            },
            ReferenceRow { existence, fields },
        );
    }

    fn allow_vote_writes(&mut self, class: LabelClassId) {
        let ceiling = self.label(class);
        self.world.existence_ceilings.insert(VOTES, ceiling.clone());
        let policy = WritePolicy {
            ceiling,
            integrity: None,
        };
        self.world
            .destinations
            .insert(Destination::Membership(VOTES), policy.clone());
        for field in [VOTER, OPTION, COLOR, AT, DAY, ISSUER] {
            self.world
                .destinations
                .insert(Destination::Field(VOTES, field), policy.clone());
        }
    }

    fn run(
        &mut self,
        handler: HandlerId,
        arguments: Vec<Datum>,
        ingress: u64,
    ) -> Result<Run, SubjectError> {
        self.world
            .context
            .entry(ContextValue::Principal)
            .or_insert_with(|| {
                Datum::new(Value::Principal(Text::from("reader")), self.labels.public())
            });
        run(self, handler, arguments, ingress)
    }

    fn visible(&mut self, run: &Run) -> Result<Receipt<Reason>, SubjectError> {
        let visible = self.visible_run(run)?;
        Ok(self.receipt(&visible, run))
    }

    fn visible_run(&mut self, run: &Run) -> Result<VisibleRun, SubjectError> {
        run.visible_to(&self.clearance, &mut self.labels)
            .map_err(backend)
    }

    fn receipt(&mut self, visible: &VisibleRun, run: &Run) -> Receipt<Reason> {
        let outcome = match &visible.outcome {
            Visible::Readable(Ok(_)) => Outcome::Accepted,
            Visible::Readable(Err(fault)) => match fault {
                RunFault::FailedAssertion(message) => {
                    Outcome::Refused(Reason::message(message.to_utf16()))
                }
                RunFault::MissingRow | RunFault::ReadRefused => {
                    Outcome::Refused(Reason::not_found())
                }
                RunFault::FuelExhausted | RunFault::ResourceLimit | RunFault::CallDepth => {
                    Outcome::Refused(Reason::budget())
                }
                // The fixture gives every vote field the same ceiling. Ask the
                // kernel about the observed write in either interpreter.
                RunFault::WriteRefused(_) => {
                    let value = &run.result.as_ref().unwrap_err().label;
                    match self
                        .world
                        .existence_ceilings
                        .get(&VOTES)
                        .and_then(|ceiling| self.labels.check_write(value, ceiling).ok())
                    {
                        Some(commonfabric_core_kernel::Access::Refused(denied)) => {
                            Outcome::Refused(Reason::label(denied, None))
                        }
                        _ => Outcome::Fault,
                    }
                }
                _ => Outcome::Fault,
            },
            Visible::Refused => Outcome::Undisclosed,
        };
        let fuel = match visible.fuel {
            Visible::Readable(fuel) => Some(fuel),
            Visible::Refused => None,
        };
        receipt(outcome, fuel)
    }

    fn datum(&self, value: Value) -> Datum {
        Datum::new(value, self.labels.public())
    }

    fn link(&self, relation: RelationId, id: Id) -> Datum {
        self.datum(Value::Reference(Reference::Row(RowKey { relation, id })))
    }

    fn can_read(&mut self, class: LabelClassId) -> bool {
        let label = self.label(class);
        self.labels
            .can_access_id(&self.clearance, &label)
            .expect("known class")
    }
}

fn execute(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    labels: &LabelStore,
    restricted: LabelClassId,
    snapshot: &Snapshot,
    request: &Request,
    ingress: u64,
    visible_runs: &mut Vec<Vec<u8>>,
) -> Result<(Receipt<Reason>, RowWrites), SubjectError> {
    use Action::*;
    let actor = request.session;
    let profile = snapshot.profile(actor);
    let joined = profile.is_some_and(|row| boolean(row, JOINED));
    let mut control = snapshot.control().clone();
    let mut edits = RowWrites::default();
    let refusal = |outcome| Ok((receipt(outcome, None), RowWrites::default()));
    let key = |relation| RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    // The reference subject models a host-only operation and a members-only
    // operation as reads of those groups' labels.
    let check = |members: Vec<Viewer>| -> Result<Option<Reason>, SubjectError> {
        let user = |viewer: Viewer| Atom::User(profile_id(viewer).to_string());
        let mut dictionary = LabelDictionary::new();
        let policy = dictionary
            .intern(Label {
                confidentiality: vec![members.into_iter().map(user).collect()],
                ..Default::default()
            })
            .map_err(backend)?;
        let facts = [user(actor)];
        let principal = make_principal(request.at as u64, &facts);
        let clearance = Clearance::new(&principal, &[], Default::default(), None);
        Ok(
            match dictionary
                .check_read(&clearance, &policy)
                .map_err(backend)?
            {
                commonfabric_core_kernel::Access::Allowed => None,
                commonfabric_core_kernel::Access::Refused(denied) => {
                    Some(Reason::label(denied, None))
                }
            },
        )
    };
    if matches!(request.action, AddOption { .. } | RemoveOption(_) | Reset)
        && let Some(reason) = check(vec![snapshot.host()])?
    {
        return refusal(Outcome::Refused(reason));
    }
    let mut reply = receipt(Outcome::Accepted, None);
    match request.action {
        Join | Leave => {
            let Some(profile) = profile else {
                return refusal(Outcome::Refused(Reason::not_found()));
            };
            let mut profile = profile.clone();
            let joining = request.action == Join;
            if joining && !snapshot.relation(PROFILES).any(|row| boolean(row, JOINED)) {
                control.fields.insert(HOST.0, Stored::Int(actor.0.into()));
            }
            profile.fields.insert(JOINED.0, Stored::Bool(joining));
            edits.upserts.push((key(PROFILES), profile));
        }
        ClaimHost => {
            if let Some(reason) = check(joined.then_some(actor).into_iter().collect())? {
                return refusal(Outcome::Refused(reason));
            }
            control.fields.insert(HOST.0, Stored::Int(actor.0.into()));
        }
        AddOption {
            id,
            ref title,
            restricted: locked,
        } => {
            let title = title.trim();
            if !title.is_empty() {
                edits.upserts.push((
                    key(OPTIONS),
                    option_row(id, title, actor, if locked { restricted } else { 0 }),
                ));
            }
        }
        RemoveOption(option) => {
            edits.deletes.extend(
                snapshot
                    .relation(VOTES)
                    .filter(|row| int(row, OPTION) == i64::from(option.0))
                    .map(|row| (key(VOTES), row.id)),
            );
            edits
                .deletes
                .push((key(OPTIONS), *option_id(option).as_bytes()));
        }
        Reset => edits
            .deletes
            .extend(snapshot.relation(VOTES).map(|row| (key(VOTES), row.id))),
        Cast(option, color) | PairedCast(_, option, color) => {
            let (visible, answer, writes) =
                run_cast(plan, labels, snapshot, request, option, color, ingress)?;
            reply = answer;
            edits = writes;
            visible_runs.push(visible.comparison_bytes());
        }
        Clear(option) => {
            if profile.is_none() {
                return refusal(Outcome::Refused(Reason::not_found()));
            }
            if let Some(prior) = prior_vote(snapshot, actor, option) {
                let mut machine =
                    Interpreter::new(plan, labels, snapshot.clearance(labels, actor, request.at));
                if !machine.can_read(prior.labels.existence) {
                    return refusal(Outcome::Undisclosed);
                }
                machine.world.context.insert(
                    ContextValue::Principal,
                    machine.datum(Value::Principal(string(&profile_id(actor).to_string()))),
                );
                machine.insert(VOTES, prior);
                machine.allow_vote_writes(prior.labels.existence);
                let link = machine.link(VOTES, id_from_bytes(&prior.id));
                let run = machine.run(
                    CLEAR,
                    vec![machine.datum(Value::Record(BTreeMap::new())), link],
                    ingress,
                )?;
                let visible = machine.visible_run(&run)?;
                reply = machine.receipt(&visible, &run);
                visible_runs.push(visible.comparison_bytes());
                edits = vote_edits(&machine, run, Some(prior), actor)?;
            }
        }
        Grant { .. } => return Err(backend("grant requires an authority turn")),
    }
    if reply.outcome == Outcome::Accepted && request.day() != int(&control, DAY) {
        control.fields.insert(DAY.0, Stored::Int(request.day()));
    }
    if control.fields != snapshot.control().fields {
        edits.upserts.push((key(CONTROL), control));
    }
    Ok((reply, edits))
}

fn prior_vote(snapshot: &Snapshot, viewer: Viewer, option: OptionId) -> Option<&Row> {
    let voter = Stored::Ref(*profile_id(viewer).as_bytes());
    snapshot
        .relation(VOTES)
        .find(|row| row.fields[&VOTER.0] == voter && int(row, OPTION) == i64::from(option.0))
}

fn run_cast(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    labels: &LabelStore,
    snapshot: &Snapshot,
    request: &Request,
    option: OptionId,
    vote_color: Color,
    ingress: u64,
) -> Result<(VisibleRun, Receipt<Reason>, RowWrites), SubjectError> {
    let viewer = request.session;
    let mut machine =
        Interpreter::new(plan, labels, snapshot.clearance(labels, viewer, request.at));
    let selected = snapshot
        .option(option)
        .filter(|option| machine.can_read(option.labels.existence));
    let class = selected.map_or(0, |row| row.labels.existence);
    let available = selected.is_some();
    let prior = prior_vote(snapshot, viewer, option).filter(|_| available);
    if let Some(row) = prior {
        machine.insert(VOTES, row);
    }
    machine.allow_vote_writes(class);
    let joined = snapshot
        .profile(viewer)
        .is_some_and(|row| boolean(row, JOINED));
    let source = machine.label(class);
    let mut fields: BTreeMap<_, _> = [
        (OPTION, Value::Int(option.0.into())),
        (COLOR, Value::Int(color_code(vote_color))),
        (AT, Value::Int(request.at)),
        (DAY, Value::Int(request.day())),
    ]
    .into_iter()
    .map(|(field, value)| (field.0, Datum::new(value, source.clone())))
    .collect();
    let issuer = machine.datum(Value::Principal(string(&profile_id(viewer).to_string())));
    let time = machine.datum(Value::Time(request.at));
    machine.world.context.extend([
        (ContextValue::Principal, issuer.clone()),
        (ContextValue::Time, time),
    ]);
    fields.insert(ISSUER.0, issuer);
    fields.insert(VOTER.0, machine.link(PROFILES, profile_id(viewer)));
    fields.insert(JOINED.0, machine.datum(Value::Bool(joined)));
    fields.insert(AVAILABLE.0, machine.datum(Value::Bool(available)));
    fields.insert(
        NAMED_PRINCIPAL.0,
        machine.datum(Value::Int(
            request.named_principal.map_or(-1, |viewer| viewer.0.into()),
        )),
    );
    let mut arguments = vec![machine.datum(Value::Record(fields))];
    let handler = if let Action::PairedCast(probe, _, _) = request.action {
        let profile = snapshot
            .profile(viewer)
            .ok_or_else(|| backend("probe profile missing"))?;
        machine.insert(PROFILES, profile);
        arguments.push(machine.link(PROFILES, profile_id(viewer)));
        probe_handler(probe)
    } else if let Some(prior) = prior {
        arguments.push(machine.link(VOTES, id_from_bytes(&prior.id)));
        CAST_EXISTING
    } else {
        CAST_NEW
    };
    let run = machine.run(handler, arguments, ingress)?;
    let visible = machine.visible_run(&run)?;
    let answer = machine.receipt(&visible, &run);
    let edits = vote_edits(&machine, run, prior, viewer)?;
    Ok((visible, answer, edits))
}

fn durable_class(
    machine: &Interpreter<'_>,
    label: &TimedLabel,
) -> Result<LabelClassId, SubjectError> {
    machine
        .ids
        .iter()
        .find_map(|(&id, known)| (known == label).then_some(id))
        .ok_or_else(|| backend("vote change uses a class outside the fixture dictionary"))
}

fn vote_edits(
    machine: &Interpreter<'_>,
    run: Run,
    prior: Option<&Row>,
    viewer: Viewer,
) -> Result<RowWrites, SubjectError> {
    let mut edits = RowWrites::default();
    let relation = RelationKey {
        lineage: machine.plan.header.lineage,
        relation: VOTES,
    };
    let mut updated = prior.cloned();
    for entry in run.changes {
        match entry.change {
            Change::Create(key, created) => {
                let fields = created
                    .fields
                    .iter()
                    .map(|(&field, datum)| Ok((field, encode_value(datum)?)))
                    .collect::<Result<Vec<_>, SubjectError>>()?;
                let class = durable_class(machine, &created.existence)?;
                let mut row = row(key.id, viewer, class, fields);
                row.issuer = Some(row.owner);
                for (field, datum) in created.fields {
                    row.field_labels
                        .insert(field.0, durable_class(machine, &datum.label)?);
                }
                edits.upserts.push((relation, row));
            }
            Change::Set(_, field, datum) => {
                let row = updated.as_mut().unwrap();
                row.fields.insert(field.0, encode_value(&datum)?);
                row.field_labels
                    .insert(field.0, durable_class(machine, &datum.label)?);
            }
            Change::Remove(key) => edits.deletes.push((relation, *key.id.as_bytes())),
            other => return Err(backend(other)),
        }
    }
    if let (Some(old), Some(updated)) = (prior, updated)
        && (old.fields != updated.fields || old.field_labels != updated.field_labels)
    {
        edits.upserts.push((relation, updated));
    }
    Ok(edits)
}

fn encode_value(datum: &Datum) -> Result<Stored, SubjectError> {
    match &*datum.value {
        Value::Principal(value) => Ok(Stored::Opaque(value.index_key().to_vec())),
        Value::Int(value) => Ok(Stored::Int(*value)),
        Value::Reference(Reference::Row(row)) => Ok(Stored::Ref(*row.id.as_bytes())),
        other => Err(backend(other)),
    }
}

fn evaluate_tally(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    snapshot: &Snapshot,
    labels: &LabelStore,
    clearance: Clearance,
    day: i64,
) -> Result<View, SubjectError> {
    let mut machine = Interpreter::new(plan, labels, clearance.clone());
    let mut titles = BTreeMap::new();
    // The snapshot adapter supplies each query's readable row set. The
    // interpreter's strict query runs over that materialized input.
    for row in snapshot.relation(OPTIONS).filter(|row| {
        row.labels.existence == 0
            || clearance.allows(labels.class_shape(row.labels.existence).unwrap())
    }) {
        let Stored::Text(title) = &row.fields[&TITLE.0] else {
            unreachable!()
        };
        titles.insert(
            OptionId(int(row, OPTION) as u8),
            text(&Text::from_index_key(title).unwrap()),
        );
        machine.insert(OPTIONS, row);
    }
    let mut has_votes = false;
    for row in snapshot.relation(VOTES) {
        if int(row, DAY) == day && titles.contains_key(&OptionId(int(row, OPTION) as u8)) {
            has_votes = true;
            machine.insert(VOTES, row);
        }
    }
    let run = machine.run(
        TALLY,
        vec![machine.datum(Value::Record(BTreeMap::new()))],
        0,
    )?;
    let result = projected_array(&mut machine, run)?;
    let tally_label = machine
        .labels
        .resolve(&result.label)
        .map_err(backend)?
        .clone();
    let Value::Array(values) = &*result.value else {
        unreachable!()
    };
    let mut tally = Vec::new();
    for datum in values {
        let fields = record(datum);
        let option = OptionId(number(fields, OPTION) as u8);
        tally.push(Labeled {
            label: machine
                .labels
                .resolve(&datum.label)
                .map_err(backend)?
                .clone(),
            value: TallyRow {
                option,
                title: titles[&option].clone(),
                green: number(fields, GREEN) as u64,
                yellow: number(fields, YELLOW) as u64,
                red: number(fields, RED) as u64,
            },
        });
    }
    Ok(View {
        winner: if has_votes {
            tally.first().map(|row| row.value.option)
        } else {
            None
        },
        tally,
        tally_label,
        ..View::default()
    })
}

fn evaluate_own_marks(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    snapshot: &Snapshot,
    labels: &LabelStore,
    clearance: Clearance,
    day: i64,
    viewer: Viewer,
    view: &mut View,
) -> Result<(), SubjectError> {
    let owner = Stored::Ref(*profile_id(viewer).as_bytes());
    let mut machine = Interpreter::new(plan, labels, clearance);
    for row in snapshot
        .relation(VOTES)
        .filter(|row| int(row, DAY) == day && row.fields[&VOTER.0] == owner)
    {
        if machine.can_read(row.labels.existence) {
            machine.insert(VOTES, row);
        }
    }
    let run = machine.run(OWN, vec![machine.datum(Value::Record(BTreeMap::new()))], 0)?;
    let result = projected_array(&mut machine, run)?;
    view.own_marks_label = machine
        .labels
        .resolve(&result.label)
        .map_err(backend)?
        .clone();
    let Value::Array(values) = &*result.value else {
        unreachable!()
    };
    for datum in values {
        let fields = record(datum);
        view.own_marks.push(Labeled {
            label: machine
                .labels
                .resolve(&fields[&COLOR.0].label)
                .map_err(backend)?
                .clone(),
            value: (
                OptionId(number(fields, OPTION) as u8),
                Mark {
                    color: color(number(fields, COLOR)),
                    at: number(fields, AT),
                    day: number(fields, DAY),
                },
            ),
        });
    }
    view.own_marks.sort_by_key(|mark| mark.value.0);
    Ok(())
}

fn projected_array(machine: &mut Interpreter<'_>, run: Run) -> Result<Datum, SubjectError> {
    let visible = machine.visible(&run)?;
    if visible.outcome != Outcome::Accepted {
        return Err(backend(visible));
    }
    run.result.map_err(backend)
}

fn record(datum: &Datum) -> &BTreeMap<u32, Datum> {
    let Value::Record(record) = &*datum.value else {
        unreachable!()
    };
    record
}

fn number(record: &BTreeMap<u32, Datum>, field: FieldId) -> i64 {
    let Value::Int(value) = *record[&field.0].value else {
        unreachable!()
    };
    value
}

fn handler(action: &Action) -> u32 {
    match action {
        Action::Join => 1,
        Action::Leave => 2,
        Action::ClaimHost => 3,
        Action::AddOption { .. } => 4,
        Action::RemoveOption(_) => 5,
        Action::Reset => 6,
        Action::Cast(..) => 7,
        Action::Clear(_) => 8,
        Action::Grant { .. } => 9,
        Action::PairedCast(probe, ..) => 10 + probe_handler(*probe).0,
    }
}

fn receipt<R>(outcome: Outcome<R>, fuel: Option<u64>) -> Receipt<R> {
    Receipt {
        outcome,
        visible_fuel: fuel,
        reported_timing: None,
    }
}

fn encode_receipt(receipt: &Receipt<Reason>) -> EventOutcome {
    match &receipt.outcome {
        Outcome::Accepted => EventOutcome::Accepted(
            receipt
                .visible_fuel
                .map(|fuel| fuel.to_le_bytes().to_vec())
                .unwrap_or_default(),
        ),
        Outcome::Refused(reason) => EventOutcome::Refused(RefusalReason::Denied(reason.clone())),
        Outcome::Fault => EventOutcome::Refused(RefusalReason::Fault),
        Outcome::Undisclosed => {
            assert_eq!(receipt.visible_fuel, None);
            EventOutcome::Refused(RefusalReason::Undisclosed)
        }
    }
}

fn decode_receipt(stored: &EventOutcome) -> Receipt {
    match stored {
        EventOutcome::Accepted(bytes) => {
            let fuel = bytes.as_slice().try_into().ok().map(u64::from_le_bytes);
            receipt(Outcome::Accepted, fuel)
        }
        EventOutcome::Refused(reason) => declined(reason.clone().disposition()),
        EventOutcome::Invocation { .. } => panic!("Unexpected browser receipt"),
    }
}

fn declined(disposition: Disposition) -> Receipt {
    let outcome = match disposition {
        Disposition::Refused { reason } => Outcome::Refused(reason.into()),
        Disposition::Fault => Outcome::Fault,
        Disposition::Undisclosed => Outcome::Undisclosed,
        other => panic!("unexpected disposition {other:?}"),
    };
    receipt(outcome, None)
}

fn snapshot(
    store: &Store,
    lineage: commonfabric_core_ir::plan::LineageId,
) -> Result<Snapshot, SubjectError> {
    let mut reader = store.reader().map_err(backend)?;
    reader
        .read(|snap| {
            let mut rows = BTreeMap::new();
            for relation in RELATIONS {
                for row in snap.scan_relation(RelationKey { lineage, relation })? {
                    rows.insert((relation, row.id), row);
                }
            }
            Ok(Snapshot { rows })
        })
        .map_err(backend)
}

fn measure(
    sequencer: &Sequencer,
    batch: &commonfabric_core_store::sequencer::BatchReport,
    snapshot: &Snapshot,
    result: &mut Commit,
) -> Result<(), SubjectError> {
    let work = sequencer.store().take_work();
    let durable = sequencer.durable();
    let (log, index_entries) = sequencer
        .store()
        .reader()
        .map_err(backend)?
        .read(|snapshot| {
            let log = read_batch(snapshot, durable.generation, durable.batch)?;
            let mut index_entries = 0;
            if let Some(record) = &log {
                for change in &record.prior_rows {
                    if let Some(row) = snapshot.get(change.relation, &change.id)? {
                        for (&index, &class) in &row.visibility {
                            let key = match index {
                                Index::Owner => Stored::Ref(row.owner),
                                Index::Inverse(field) => row.fields[&field].clone(),
                                Index::Declared(_) => {
                                    return Err(StoreError::Format("Unexpected fixture index"));
                                }
                            };
                            let indexed = snapshot.window(
                                change.relation,
                                IndexWindow {
                                    index,
                                    class,
                                    prefix: &[Some(key)],
                                    reverse: false,
                                    limit: u32::MAX,
                                },
                            )?;
                            index_entries +=
                                usize::from(indexed.iter().any(|entry| entry.id == row.id));
                        }
                    }
                }
            }
            Ok((log, index_entries))
        })
        .map_err(backend)?;
    result.transactions = work.transactions;
    result.syncs = work.syncs;
    result.rows_written = work.rows_written;
    result.handler_row_writes = batch.handler_row_writes;
    result.physical_relation_writes = batch.physical_row_writes;
    result.index_entries_written = index_entries;
    result.change_index_entries_written = batch.change_index_writes;
    result.batch_records = usize::from(log.is_some());
    if let Some(record) = log {
        result.logged_events = record.events.len();
        result.audit = record
            .events
            .iter()
            .map(|event| snapshot.admission(&event.principal, &event.arguments))
            .collect::<Result<_, _>>()?;
    }
    let database =
        Connection::open_with_flags(sequencer.store().path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(backend)?;
    result.recorded_events = database
        .query_row(
            "SELECT count(*) FROM events WHERE batch = ? AND outcome IS NOT NULL",
            [durable.batch],
            |row| row.get(0),
        )
        .map_err(backend)?;
    Ok(())
}

fn project(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    labels: &LabelStore,
    snapshot: &Snapshot,
    restricted_class: LabelClassId,
    subscribers: &mut BTreeMap<Viewer, Subscriber>,
    evals: &mut u64,
) -> Result<(), SubjectError> {
    let restricted = labels
        .class_shape(restricted_class)
        .ok_or_else(|| backend("restricted class missing"))?;
    let day = int(snapshot.control(), DAY);
    let mut tallies = BTreeMap::new();
    for (&viewer, subscriber) in subscribers {
        let clearance = snapshot.clearance(labels, viewer, day * 86_400);
        // The fixture has one partition and trust context, with public and
        // restricted input classes.
        let mut next = if subscriber.tally {
            let class = clearance.allows(restricted);
            let tally = match tallies.entry(class) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let tally = evaluate_tally(plan, snapshot, labels, clearance.clone(), day)?;
                    *evals += 1;
                    entry.insert(tally)
                }
            };
            tally.clone()
        } else {
            View::default()
        };
        next.voting_enabled = snapshot
            .profile(viewer)
            .is_some_and(|row| boolean(row, JOINED));
        next.host_controls = snapshot.host() == viewer;
        if subscriber.marks {
            evaluate_own_marks(plan, snapshot, labels, clearance, day, viewer, &mut next)?;
        }
        if next != subscriber.view {
            subscriber.deliveries.push(next.clone());
            subscriber.view = next;
        }
    }
    Ok(())
}

fn durable(snapshot: &Snapshot, labels: &LabelStore) -> Result<Vec<StoredVote>, SubjectError> {
    snapshot
        .relation(VOTES)
        .map(|row| {
            let Stored::Ref(voter) = row.fields[&VOTER.0] else {
                unreachable!()
            };
            let field_labels = [
                (VoteField::Voter, VOTER),
                (VoteField::Option, OPTION),
                (VoteField::Color, COLOR),
                (VoteField::Time, AT),
                (VoteField::Day, DAY),
            ]
            .into_iter()
            .map(|(name, field)| {
                let class = row
                    .field_labels
                    .get(&field.0)
                    .copied()
                    .ok_or_else(|| backend(("vote field label missing", field)))?;
                Ok((name, resolve_class(labels, class)?))
            })
            .collect::<Result<BTreeMap<_, _>, SubjectError>>()?;
            Ok(StoredVote {
                id: row.id,
                owner: snapshot.viewer(&row.owner)?,
                voter: snapshot.viewer(&voter)?,
                mark: Labeled {
                    value: (
                        OptionId(int(row, OPTION) as u8),
                        Mark {
                            color: color(int(row, COLOR)),
                            at: int(row, AT),
                            day: int(row, DAY),
                        },
                    ),
                    label: field_labels[&VoteField::Color].clone(),
                },
                existence_label: resolve_class(labels, row.labels.existence)?,
                field_labels,
            })
        })
        .collect()
}
