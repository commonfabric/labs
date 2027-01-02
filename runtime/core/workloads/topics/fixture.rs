//! Drives the verified Topics plan through a file-backed store and sequencer.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use commonfabric_core_exec::{
    Datum, Reference, Refusal, RowKey, Value, World,
    cfc::Session,
    client::{self, BrowserPolicy, ConfirmedRow},
    eval::{
        EvalCounters, Evaluator, QueryOutput,
        indexed::{Access, EqualitySeek, Source},
    },
    runtime::{Change, Destination, WritePolicy},
};
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{
    Atom, Clearance, Label, LabelDictionary, MemoPosition, TimedLabel, make_principal,
};
use commonfabric_core_store::{
    binding::{self, Row, Snapshot, Store, Work},
    events::{Admission, EventTarget, PrincipalId},
    image,
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument, RefusalReason},
    park::{OpenSpace, ParkedSpace, SpaceLifecycle},
    schema::{Index, RelationKey, Value as Stored},
    search,
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent},
};
use commonfabric_core_verify::InstalledPlan;
use commonfabric_core_workloads::topics::*;

pub const FUEL: u64 = 40_000_000;
pub type RowId = [u8; 32];
pub const READER: Viewer = Viewer {
    name: "reader",
    restricted: false,
};
pub const OTHER: Viewer = Viewer {
    name: "other",
    restricted: false,
};
pub const OWNER: Viewer = Viewer {
    name: "owner",
    restricted: true,
};

#[derive(Clone, Copy)]
pub struct Viewer {
    pub name: &'static str,
    pub restricted: bool,
}

#[derive(Clone)]
pub struct Action {
    pub handler: HandlerId,
    pub fields: Vec<Value>,
    pub private: bool,
}

impl Action {
    pub fn new(handler: HandlerId, fields: Vec<Value>) -> Self {
        Self {
            handler,
            fields,
            private: false,
        }
    }
}

pub fn text(s: impl AsRef<str>) -> Value {
    Value::Text(s.as_ref().into())
}

pub fn reference(relation: RelationId, id: RowId) -> Value {
    Value::Reference(Reference::Row(RowKey {
        relation,
        id: Id::from_bytes(id),
    }))
}

pub fn file(counter: RowId, title: &str, body: &str) -> Action {
    Action::new(
        FILE,
        vec![reference(COUNTERS, counter), text(title), text(body)],
    )
}

pub fn title(row: RowId, title: &str) -> Action {
    Action::new(UPDATE_TOPIC, vec![reference(TOPICS, row), text(title)])
}

pub struct Fixture {
    path: PathBuf,
    pub engine: Engine,
    pub life: SpaceLifecycle<'static>,
    pub counter: RowId,
    pub topics: Vec<RowId>,
    pub clock: i64,
}

impl Fixture {
    pub fn new(path: &Path, mixed: bool, fts: bool) -> Self {
        let plan = plan();
        let hash = executable_hash(&plan).unwrap();
        let mut store = Store::open(path).unwrap();
        store.install_plan(&plan).unwrap();
        let identity = store.space_identity().unwrap();
        let key = |relation| RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let indexes = plan
            .relations
            .keys()
            .map(|&relation| (relation, store.indexes(key(relation)).unwrap()))
            .collect();
        let mut topic_columns = client::storage_columns(&plan, TOPICS).unwrap();
        topic_columns.indexes = store.image_indexes(key(TOPICS)).unwrap();
        let mut label_store = LabelStore::open(&store).unwrap();
        let secret = Label {
            confidentiality: vec![vec![Atom::User("restricted-topic".into())]],
            ..Default::default()
        };
        let restricted = mixed.then(|| {
            label_store
                .write(&mut store, |tx| tx.intern_class(secret.clone()))
                .unwrap()
        });
        let mut labels = LabelDictionary::new();
        let mut classes = BTreeMap::from([(0, labels.public())]);
        if let Some(class) = restricted {
            classes.insert(class, labels.intern(secret).unwrap());
        }
        if fts {
            store
                .write(|writer| writer.create_text_index(fts_index()))
                .unwrap();
        }
        store.park().unwrap();
        let installed = InstalledPlan::from_executable(plan, hash).unwrap();
        let engine = Engine {
            installed,
            hash: hash.0,
            identity,
            indexes,
            topic_columns,
            labels: RefCell::new(labels),
            classes,
            restricted,
            fts,
        };
        let mut result = Self {
            path: path.to_owned(),
            engine,
            life: SpaceLifecycle::new(ParkedSpace::new(path)),
            counter: [0; 32],
            topics: vec![],
            clock: 0,
        };
        let (initialized, _) = result.submit(&[Action::new(INITIALIZE, vec![])]);
        result.counter = created(&initialized, COUNTERS)[0];
        result
    }

    pub fn wake_for_read(&mut self) -> &OpenSpace<'static> {
        self.life.open_for_read(0, |_| Ok(())).unwrap()
    }

    pub fn wake(&mut self) -> &mut OpenSpace<'static> {
        self.life.open_space(0, |_| Ok(())).unwrap()
    }

    pub fn park(&mut self) {
        self.life.park(&Default::default(), |_| Ok(())).unwrap();
    }

    pub fn submit(&mut self, actions: &[Action]) -> (BatchReport, Work) {
        self.clock += 1;
        let live = self.life.open_space(0, |_| Ok(())).unwrap();
        live.take_work();
        let report = self.engine.submit(live, actions, self.clock);
        let work = live.take_work();
        (report, work)
    }

    pub fn accepted(&mut self, actions: &[Action]) -> BatchReport {
        let (report, _) = self.submit(actions);
        assert_eq!(report.accepted, actions.len(), "{:?}", report.outcomes);
        report
    }

    pub fn seed(&mut self, count: usize, body: impl Fn(usize) -> String) {
        let first = self.topics.len();
        for chunk in (first..first + count)
            .collect::<Vec<_>>()
            .chunks(if self.engine.fts { 10 } else { 100 })
        {
            let actions = chunk
                .iter()
                .map(|&i| file(self.counter, &format!("Topic {i:05}"), &body(i)))
                .collect::<Vec<_>>();
            let report = self.accepted(&actions);
            // Outcomes follow admission order. Changes are stored in row-key order.
            self.topics.extend(created(&report, TOPICS));
            if self.engine.fts && self.topics.len().is_multiple_of(200) {
                self.compact_text_index();
            }
        }
    }

    /// Records the changes of the filing window by its key from now on, so that
    /// a parked reader of the window can catch up. Each later write of a topic
    /// then costs more.
    pub fn follow_filing_window(&mut self) {
        self.park();
        let mut store = Store::open(&self.path).unwrap();
        store
            .name_index(self.engine.key(TOPICS), Index::Declared(FILING_INDEX.0))
            .unwrap();
        store.park().unwrap();
    }

    fn compact_text_index(&mut self) {
        // FTS5's segment cap applies even when the database has free disk.
        // The store schedules bounded merges separately from event commits.
        self.park();
        let mut store = Store::open(&self.path).unwrap();
        for _ in 0..8 {
            store.merge_text_index(fts_index()).unwrap();
        }
        store.park().unwrap();
    }

    pub fn history(&mut self, count: usize, rows: &[RowId]) {
        let batch = rows.len().min(100);
        assert_ne!(batch, 0);
        for start in (0..count).step_by(batch) {
            let actions = (start..(start + batch).min(count))
                .zip(rows)
                .map(|(i, &row)| title(row, &format!("History {i:05}")))
                .collect::<Vec<_>>();
            let report = self.accepted(&actions);
            assert_eq!(report.physical_row_writes, actions.len());
        }
    }

    pub fn read(
        &mut self,
        view: ViewId,
        args: &[Value],
        viewer: Viewer,
        indexed: bool,
    ) -> (Result<QueryOutput, Refusal>, Work, EvalCounters) {
        let live = self.life.open_for_read(0, |_| Ok(())).unwrap();
        self.engine.read(
            live,
            view,
            args,
            viewer,
            indexed,
            (self.clock, MemoPosition::default()),
        )
    }
}

pub struct Engine {
    installed: InstalledPlan,
    hash: [u8; 32],
    identity: SpaceIdentity,
    indexes: BTreeMap<RelationId, Vec<Index>>,
    pub topic_columns: image::RelationColumnSpec,
    labels: RefCell<LabelDictionary>,
    classes: BTreeMap<u32, TimedLabel>,
    restricted: Option<u32>,
    fts: bool,
}

impl Engine {
    pub fn plan(&self) -> &ExecutablePlan {
        self.installed.verified().executable()
    }

    pub fn key(&self, relation: RelationId) -> RelationKey {
        RelationKey {
            lineage: self.plan().header.lineage,
            relation,
        }
    }

    fn session(&self, viewer: Viewer, time: i64, position: MemoPosition) -> Session {
        let mut facts = vec![Atom::User(viewer.name.into())];
        if viewer.restricted {
            facts.push(Atom::User("restricted-topic".into()));
        }
        Session::authenticated(
            viewer.name.into(),
            self.classes[&0].clone(),
            Clearance::new(&make_principal(time as u64, &facts), &[], position, None),
            vec![],
            vec![],
            time,
        )
    }

    fn world(&self, writing: Option<Viewer>) -> World {
        let public = self.classes[&0].clone();
        let mut world = World::default();
        for (&relation, def) in &self.plan().relations {
            world.existence.insert(relation, public.clone());
            let mixed = matches!(relation, TOPICS | MENTIONS);
            let ceiling = self
                .restricted
                .filter(|_| mixed)
                .map_or(&public, |class| &self.classes[&class]);
            if writing.is_none() {
                world.existence_ceilings.insert(relation, ceiling.clone());
            }
            if let Some(viewer) = writing {
                let ceiling = if viewer.restricted { ceiling } else { &public };
                world.destinations.insert(
                    Destination::Membership(relation),
                    WritePolicy {
                        ceiling: ceiling.clone(),
                        integrity: None,
                    },
                );
                for &field in def.fields.keys() {
                    world.destinations.insert(
                        Destination::Field(relation, field),
                        WritePolicy {
                            ceiling: ceiling.clone(),
                            integrity: None,
                        },
                    );
                }
            }
            for &field in def.fields.keys() {
                world.field_labels.insert((relation, field), public.clone());
            }
        }
        world
    }

    pub fn submit(&self, live: &mut OpenSpace<'_>, actions: &[Action], time: i64) -> BatchReport {
        let verified = self.installed.verified();
        let empty = BTreeMap::new();
        let authority = BTreeMap::new();
        let mut labels = self.labels.borrow_mut();
        let text_edits = RefCell::new(Vec::new());
        let queued = actions
            .iter()
            .map(|action| {
                let actor = if action.private {
                    PrincipalId([2; 32])
                } else {
                    PrincipalId([1; 32])
                };
                let target = EventTarget {
                    instance: [3; 32],
                    handler: action.handler.0,
                    owning_row: None,
                };
                let Admission::New(admitted) = live
                    .admit(actor, target, None, time * 1000, time * 1000)
                    .unwrap()
                else {
                    panic!("benchmark action was not admitted")
                };
                let event = self.argument(action);
                let argument_type = self.plan().handlers[&action.handler].argument_row_type;
                let TypeDef::Row { fields } = &self.plan().types[argument_type.0 as usize] else {
                    unreachable!("handler argument must be a row");
                };
                let Value::Record(values) = &*event.value else {
                    unreachable!("handler argument must be a record");
                };
                let value = Stored::Record(
                    fields
                        .iter()
                        .map(|(&field, ty)| {
                            (
                                field.0,
                                client::encode_field(self.plan(), ty.ty, &values[&field.0])
                                    .unwrap(),
                            )
                        })
                        .collect(),
                );
                let argument = LoggedArgument {
                    value: serde_json::to_vec(&value).unwrap(),
                    label: if action.private {
                        self.restricted.unwrap()
                    } else {
                        0
                    },
                };
                (
                    admitted.queue(self.hash, vec![argument], None, time * 1000, [0; 32]),
                    event,
                )
            })
            .collect::<Vec<_>>();
        let arguments = queued
            .iter()
            .zip(actions)
            .map(|((event, value), action)| (event.ingress, (action, value)))
            .collect::<BTreeMap<_, _>>();
        let events = queued.iter().map(|(event, _)| event.clone()).collect();
        let mut handler = |event: &QueuedEvent, overlay: &mut OverlayView<'_>| {
            let (action, value) = arguments[&event.ingress];
            let viewer = if action.private { OWNER } else { READER };
            let mut world = self.world(Some(viewer));
            let mut loaded = BTreeMap::new();
            for field in &action.fields {
                if let Value::Reference(Reference::Row(key)) = field {
                    self.load_input(overlay, key.relation, *key.id.as_bytes(), &mut loaded)?;
                }
            }
            self.materialize(&mut world, loaded.values().cloned(), time);
            let session = self.session(viewer, time, MemoPosition::default());
            let evaluator = Evaluator::new(
                &verified,
                &world,
                &session,
                &self.identity,
                &empty,
                &authority,
            );
            let run = match evaluator.run_handler(
                action.handler,
                vec![value.clone()],
                event.ingress,
                &mut labels,
                FUEL,
            ) {
                Ok(run) => run,
                Err(error) => {
                    return Ok(EventOverlay::new(EventOutcome::Refused(
                        match error.disposition() {
                            commonfabric_core_store::schema::outcome::Disposition::Refused {
                                reason,
                            } => RefusalReason::Denied(reason),
                            _ => RefusalReason::Fault,
                        },
                    )));
                }
            };
            let mut changes = EventOverlay::new(EventOutcome::Accepted(vec![]));
            let mut inserted = Vec::new();
            let mut edits = BTreeMap::new();
            for step in run.changes {
                match step.change {
                    Change::Create(key, row) => {
                        let id = *key.id.as_bytes();
                        let class = self.class(&row.existence);
                        let stored = Row {
                            id,
                            partition: 0,
                            owner: event.principal,
                            issuer: None,
                            labels: binding::RowLabels {
                                existence: class,
                                ..Default::default()
                            },
                            expiry: None,
                            version: 0,
                            occurrence: Some(event.ingress.to_be_bytes().to_vec()),
                            fields: BTreeMap::new(),
                            field_labels: BTreeMap::new(),
                            reference_labels: BTreeMap::new(),
                            visibility: self.indexes[&key.relation]
                                .iter()
                                .map(|&index| (index, class))
                                .collect(),
                        };
                        edits.insert(id, (key.relation, stored));
                        for (field, value) in row.fields {
                            self.put_field(
                                &mut edits.get_mut(&id).unwrap().1,
                                key.relation,
                                field,
                                &value,
                            );
                        }
                        inserted.extend_from_slice(&key.relation.0.to_le_bytes());
                        inserted.extend_from_slice(&id);
                    }
                    Change::Set(key, field, value) => {
                        let id = *key.id.as_bytes();
                        let (_, row) = edits.entry(id).or_insert_with(|| loaded[&id].clone());
                        self.put_field(row, key.relation, field, &value);
                    }
                    Change::Remove(key) => {
                        let id = *key.id.as_bytes();
                        changes.deletes.push((self.key(key.relation), id));
                    }
                    _ => return Err(binding::Error::Format("Unexpected Topics handler effect")),
                }
            }
            for (id, (relation, row)) in edits {
                if self.fts && relation == TOPICS {
                    text_edits
                        .borrow_mut()
                        .push((loaded.get(&id).map(|(_, row)| row.clone()), row.clone()));
                }
                changes.upserts.push((self.key(relation), row));
            }
            changes.commit_decision = EventOutcome::Accepted(inserted);
            Ok(changes)
        };
        let write_plane = self.fts.then(|| {
            let updates = &text_edits;
            Box::new(move |writer: &binding::Writer<'_>, _: &[_]| {
                for (before, after) in updates.borrow().iter() {
                    let key = search::RowKey {
                        relation: TOPICS.0,
                        id: after.id.to_vec(),
                    };
                    let old_fields = before.as_ref().map(search_fields);
                    let new_fields = search_fields(after);
                    let old = before
                        .as_ref()
                        .zip(old_fields.as_ref())
                        .map(|(row, fields)| document(&key, row, fields));
                    let new = document(&key, after, &new_fields);
                    writer.change_text_index(fts_index(), old.as_ref(), Some(&new))?;
                }
                Ok(())
            }) as commonfabric_core_store::sequencer::PlaneWriter<'_>
        });
        live.submit(
            events,
            &mut handler,
            BatchOptions {
                coarse_time_ms: time * 1000,
                write_plane,
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn class(&self, label: &TimedLabel) -> u32 {
        self.classes
            .iter()
            .find(|(_, known)| known.class_id() == label.class_id())
            .map(|(&class, _)| class)
            .unwrap()
    }

    fn put_field(&self, row: &mut Row, relation: RelationId, field: FieldId, value: &Datum) {
        let ty = self.plan().relations[&relation].fields[&field].ty.ty;
        row.fields.insert(
            field.0,
            client::encode_field(self.plan(), ty, value).unwrap(),
        );
        row.field_labels.insert(field.0, self.class(&value.label));
    }

    fn argument(&self, action: &Action) -> Datum {
        let public = self.classes[&0].clone();
        let label = if action.private {
            self.classes[&self.restricted.unwrap()].clone()
        } else {
            public.clone()
        };
        Datum::new(
            Value::Record(
                action
                    .fields
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(i, field)| (i as u32, Datum::new(field, label.clone())))
                    .collect(),
            ),
            public,
        )
    }

    fn load_input(
        &self,
        overlay: &OverlayView<'_>,
        relation: RelationId,
        id: RowId,
        rows: &mut BTreeMap<RowId, (RelationId, Row)>,
    ) -> binding::Result<()> {
        if rows.contains_key(&id) {
            return Ok(());
        }
        if let Some(row) = overlay.get(self.key(relation), &id)? {
            let references = row
                .fields
                .iter()
                .filter_map(|(&field, value)| {
                    let Stored::Ref(id) = value else { return None };
                    let ty = self.plan().relations[&relation].fields[&FieldId(field)]
                        .ty
                        .ty;
                    let TypeDef::Reference {
                        kind: RefKind::RowRef { row_type },
                    } = self.plan().types[ty.0 as usize]
                    else {
                        unreachable!()
                    };
                    let (&related, _) = self
                        .plan()
                        .relations
                        .iter()
                        .find(|(_, def)| def.row_type == row_type)
                        .unwrap();
                    Some((related, *id))
                })
                .collect::<Vec<_>>();
            rows.insert(id, (relation, row));
            for (rel, id) in references {
                self.load_input(overlay, rel, id, rows)?;
            }
        }
        Ok(())
    }

    fn materialize(
        &self,
        world: &mut World,
        rows: impl IntoIterator<Item = (RelationId, Row)>,
        time: i64,
    ) {
        let policy = BrowserPolicy {
            time: time as u64,
            ..Default::default()
        };
        let rows = rows
            .into_iter()
            .map(|(relation, row)| ConfirmedRow {
                relation,
                row: row.into(),
            })
            .collect::<Vec<_>>();
        let references = rows.iter().map(|row| (row.row.id, row.relation)).collect();
        client::update_rows(
            world,
            &policy,
            self.plan(),
            rows,
            &self.classes,
            &self.classes[&0].clone(),
            &references,
        )
        .unwrap();
    }

    pub fn read(
        &self,
        live: &OpenSpace<'_>,
        view: ViewId,
        args: &[Value],
        viewer: Viewer,
        indexed: bool,
        (time, position): (i64, MemoPosition),
    ) -> (Result<QueryOutput, Refusal>, Work, EvalCounters) {
        let (result, work) = live
            .read(|snapshot| {
                self.read_snapshot(snapshot, view, args, viewer, indexed, (time, position))
            })
            .unwrap();
        (result.0, work, result.1)
    }

    pub fn read_snapshot(
        &self,
        snapshot: &Snapshot<'_>,
        view: ViewId,
        args: &[Value],
        viewer: Viewer,
        indexed: bool,
        (time, position): (i64, MemoPosition),
    ) -> binding::Result<(Result<QueryOutput, Refusal>, EvalCounters)> {
        let window = indexed && matches!(view, ACTIVITY | LISTING);
        let world = if window {
            self.world(None)
        } else if indexed
            && self.restricted.is_none()
            && matches!(
                view,
                DETAIL | DETAIL_COMMENTS | DETAIL_LINKS | MENTIONED_BY | STRICT_BACKLINKS
            )
        {
            // This fixture has a single public class unless it installs a
            // restricted class. Mixed boards need all skip audits and labels.
            match self.selection(snapshot, view, args, time) {
                Ok(world) => world,
                Err(error) => return Ok((Err(error), EvalCounters::default())),
            }
        } else {
            self.load_world(snapshot, view, time)?
        };
        let source = window.then(|| Access {
            source: Source::Sqlite(snapshot, self.key(TOPICS)),
            classes: &self.classes,
        });
        Ok(self.evaluate(&world, view, args, viewer, source, (time, position)))
    }

    /// Binds the leading equality and the independent source side of a backlink
    /// at one snapshot. The verified graph still filters, deduplicates and joins.
    fn selection(
        &self,
        snapshot: &Snapshot<'_>,
        view: ViewId,
        args: &[Value],
        time: i64,
    ) -> Result<World, Refusal> {
        let plan = self.plan();
        let query = plan.views[&view].query;
        let seek = EqualitySeek::parameter(plan, query).ok_or(Refusal::InvalidInput)?;
        let [argument] = args else {
            return Err(Refusal::InvalidInput);
        };
        let value = client::encode_field(
            plan,
            plan.queries[&query].parameters[0].ty,
            &Datum::new(argument.clone(), self.classes[&0].clone()),
        )?;
        let read = |seek: &EqualitySeek, value| {
            seek.read(Source::Sqlite(snapshot, seek.relation()), &[0], value, time)
        };
        let mut rows = read(&seek, value)?
            .into_iter()
            .map(|row| ConfirmedRow {
                relation: seek.relation().relation,
                row,
            })
            .collect::<Vec<_>>();
        let mut references = BTreeMap::new();
        // Only topic references occur in these stored inputs. Handlers resolve
        // them before insertion and the plan never removes a topic.
        for input in &rows {
            for value in input.row.fields.values() {
                if let Stored::Ref(id) = value {
                    references.insert(*id, TOPICS);
                }
            }
        }
        if seek.relation().relation == MENTIONS {
            let topics = EqualitySeek::column(plan, TOPICS, NUMBER).ok_or(Refusal::InvalidInput)?;
            let mut sources = BTreeSet::new();
            for mention in &rows {
                let Stored::Int(number) = mention.row.fields[&SOURCE_NUMBER.0] else {
                    return Err(Refusal::InvalidInput);
                };
                sources.insert(number);
            }
            for number in sources {
                rows.extend(read(&topics, Stored::Int(number))?.into_iter().map(|row| {
                    ConfirmedRow {
                        relation: TOPICS,
                        row,
                    }
                }));
            }
        }
        let mut world = self.world(None);
        client::update_rows(
            &mut world,
            &BrowserPolicy {
                time: time as u64,
                ..Default::default()
            },
            plan,
            rows,
            &self.classes,
            &self.classes[&0],
            &references,
        )?;
        Ok(world)
    }

    pub fn load_world(
        &self,
        snapshot: &Snapshot<'_>,
        view: ViewId,
        time: i64,
    ) -> binding::Result<World> {
        let mut world = self.world(None);
        let mut relations = self.plan().views[&view]
            .inputs
            .iter()
            .filter_map(|input| {
                if let ViewInput::Relation { relation } = input {
                    Some(*relation)
                } else {
                    None
                }
            })
            .collect::<BTreeSet<_>>();
        if [COMMENTS, LINKS, MENTIONS]
            .iter()
            .any(|rel| relations.contains(rel))
        {
            relations.insert(TOPICS);
        }
        let mut rows = vec![];
        for relation in relations {
            rows.extend(
                snapshot
                    .scan_relation(self.key(relation))?
                    .into_iter()
                    .map(|row| (relation, row)),
            );
        }
        self.materialize(&mut world, rows, time);
        Ok(world)
    }

    pub fn evaluate(
        &self,
        world: &World,
        view: ViewId,
        args: &[Value],
        viewer: Viewer,
        access: Option<Access<'_>>,
        (time, position): (i64, MemoPosition),
    ) -> (Result<QueryOutput, Refusal>, EvalCounters) {
        // The plan was verified at installation. Borrow that same executable for this request.
        let verified = self.installed.verified();
        let mut labels = self.labels.borrow_mut();
        labels.advance_positions(position).unwrap();
        let session = self.session(viewer, time, position);
        let empty = BTreeMap::new();
        let authority = BTreeMap::new();
        let mut evaluator = Evaluator::new(
            &verified,
            world,
            &session,
            &self.identity,
            &empty,
            &authority,
        );
        let audited = RefCell::new(Vec::new());
        let audit = |key: &RowKey| {
            audited.borrow_mut().push(key.clone());
            Ok(())
        };
        evaluator.audit = Some(&audit);
        let args = args
            .iter()
            .cloned()
            .map(|value| Datum::new(value, labels.public()))
            .collect::<Vec<_>>();
        let mut counters = EvalCounters::default();
        let result = evaluator.read_view(view, &args, access, &mut labels, FUEL, &mut counters);
        (result, counters)
    }

    pub fn search(&self, live: &OpenSpace<'_>, query: &str) -> (search::Results, Work) {
        live.read(|snapshot| {
            let mut dictionary = self.labels.borrow_mut();
            let mut access = search::Access {
                known_existence: &[0].into(),
                readable: &self.classes,
                dictionary: &mut dictionary,
                mode: search::RowMode::Strict,
            };
            fn configured<T: Default, R>(
                run: impl FnOnce(&T) -> R,
                configure: impl FnOnce(&mut T),
            ) -> R {
                let mut options = T::default();
                configure(&mut options);
                run(&options)
            }
            configured(
                |options| {
                    snapshot.search_text(
                        &[search::Source {
                            index: fts_index(),
                            equality: &[],
                        }],
                        &mut access,
                        &query.into(),
                        options,
                        search::Window {
                            offset: 0,
                            limit: WINDOW_ROWS as usize,
                            after: None,
                        },
                        |snapshot, _, key| {
                            let row = snapshot
                                .get(self.key(TOPICS), key.id.as_slice().try_into().unwrap())?
                                .unwrap();
                            Ok(search_fields(&row))
                        },
                    )
                },
                |options| {
                    options.prefix = true;
                    options.weights = Some(vec![2.0, 1.0]);
                },
            )
            .map_err(|_| binding::Error::Format("FTS5 query failed"))
        })
        .unwrap()
    }
}

pub fn created(report: &BatchReport, relation: RelationId) -> Vec<RowId> {
    report
        .outcomes
        .iter()
        .flat_map(|(_, outcome)| match outcome {
            EventOutcome::Accepted(bytes) => bytes.chunks_exact(36),
            _ => [].chunks_exact(36),
        })
        .filter(|chunk| chunk[..4] == relation.0.to_le_bytes())
        .map(|chunk| chunk[4..].try_into().unwrap())
        .collect()
}

fn fts_index() -> search::Index {
    search::Index {
        id: TEXT_INDEX.0,
        fields: 2,
    }
}

fn search_fields(row: &Row) -> Vec<Text> {
    [TITLE, BODY]
        .iter()
        .map(|field| {
            let Stored::Text(bytes) = &row.fields[&field.0] else {
                unreachable!()
            };
            Text::from_index_key(bytes).unwrap()
        })
        .collect()
}

fn document<'a>(key: &'a search::RowKey, row: &Row, fields: &'a [Text]) -> search::Document<'a> {
    search::Document {
        key,
        position: u64::from_be_bytes(
            row.occurrence
                .as_ref()
                .unwrap()
                .as_slice()
                .try_into()
                .unwrap(),
        ),
        existence: row.labels.existence,
        contribution: row.labels.existence,
        equality: &[],
        fields,
        tested: &[],
    }
}
