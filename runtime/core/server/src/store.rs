//! SQLite-backed turns. The evaluator alone constructs row patches and views.

mod activity_rank;
mod actor_positions;
mod append_order;
mod batch_log;
mod child_viewers;
mod view_cache;
mod view_clock;
mod view_positions;
use view_cache::SharedViews;
pub(crate) use view_cache::ViewConsumer;
pub(crate) mod attachment_migration;
pub(crate) mod chat_files;
mod collection_inputs;
mod collection_layout;
#[cfg(test)]
mod crash_tests;
mod dialog;
mod effects;
mod embedding;
mod event_source;
mod image;
pub(crate) use image::Candidate as ImageCandidate;
pub(crate) mod boolean_undo;
pub(crate) mod civil_calendar;
mod ingress;
mod installed;
mod item_archive;
mod item_children;
mod kept_rows;
pub(crate) mod lifecycle;
mod locked_primitive;
mod locked_text;
pub(crate) mod lunch_period;
mod maintenance;
mod mixed_rows;
mod nearest;
mod peer_generation;
mod period_carry;
mod prose_spans;
mod public_edited_window;
mod public_item_window;
mod public_prose_references;
mod public_record;
mod public_rules;
mod public_search;
mod query_binding;
mod reference_lookup;
pub(crate) mod room_access;
pub(crate) mod room_directory;
mod row_storage;
mod scalar_observation;
mod source_debug;
mod topics_activity;
mod topics_links;
mod topics_mentions;
mod topics_search;
pub(crate) mod transform;
mod web_link_input;
pub(crate) use public_record::ItemKey;
pub(crate) use public_search::Window as PublicSearchWindow;
pub(crate) mod upgrade;
pub(crate) mod wal;
#[cfg(test)]
mod wal_tests;
mod window_pager;
mod windows;
use commonfabric_core_ir::identity::{Cause, Derivation, Id, IdentityKey, SiteId, SpaceIdentity};
use ingress::Writer;
#[cfg(test)]
mod batch_tests;
#[cfg(test)]
mod lunch_batch_tests;
#[cfg(test)]
mod shared_view_tests;
use batch_log::BatchLog;

use commonfabric_core_engine::CompiledPlan;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Failure, InstanceId, Result,
    sequencer::Admission,
    session_role::{self, Role, Session},
};

/// Whether a fixture that supports only unlabeled stores must refuse this store.
pub(crate) fn has_cfc_metadata(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM crr_declared_policy)
             OR EXISTS(SELECT 1 FROM crr_view_grant)
             OR EXISTS(SELECT 1 FROM crr_confidentiality)
             OR EXISTS(SELECT 1 FROM crr_integrity)
             OR EXISTS(SELECT 1 FROM crr_label_position)",
        [],
        |row| row.get(0),
    )
}

pub(crate) struct SessionPlan {
    pub(crate) source: Value,
    compiled: Arc<CompiledPlan>,
}

impl SessionPlan {
    pub(crate) fn default_view(
        &self,
        actor: &Session,
        inputs: &[String],
        view: &Value,
    ) -> Result<Value> {
        // Carry only public rows from this actor's checked read. A new tab has no local rows.
        let mut snapshot = serde_json::Map::new();
        for table in inputs {
            let mut rows = serde_json::Map::new();
            let projected = view[table]
                .as_array()
                .ok_or_else(|| Failure::new(409, "Missing tab input"))?;
            for row in projected {
                let mut fields = row
                    .as_object()
                    .cloned()
                    .ok_or_else(|| Failure::new(409, "Invalid tab input row"))?;
                let key = fields
                    .remove("$key")
                    .ok_or_else(|| Failure::new(409, "Missing tab input row key"))?;
                let key = key
                    .as_str()
                    .ok_or_else(|| Failure::new(409, "Invalid tab input row key"))?;
                rows.insert(key.to_owned(), Value::Object(fields));
            }
            snapshot.insert(table.clone(), Value::Object(rows));
        }
        let mut result = self.compiled.evaluate(json!({
            "op": "read", "snapshot": snapshot, "actor": {"id": actor.id, "role": "writer"}
        }));
        if result["ok"] != true || !result["view"].is_object() {
            return Err(Failure::new(
                409,
                "The tab's initial view could not be evaluated",
            ));
        }
        Ok(result["view"].take())
    }
}

#[derive(Clone)]
pub(crate) struct Program {
    pub(crate) plan: Value,
    compiled: Arc<CompiledPlan>,
    pub(crate) digest: String,
    pub(crate) source_file: Option<String>,
    pub(crate) source: Option<Arc<str>>,
    pub(crate) display: Arc<Value>,
    pub(crate) session_plan: Option<Arc<SessionPlan>>,
    pub(crate) session_inputs: Vec<String>,
    pub(crate) session_transfers: BTreeMap<String, upgrade::session_state::Transfer>,
    reference_lookup: Option<reference_lookup::Lookup>,
    public_record: Option<public_record::Lookup>,
    public_item_window: Option<Box<public_item_window::Window>>,
    public_prose_references: Option<Box<public_prose_references::Binding>>,
    public_edited_window: Option<Box<public_edited_window::Window>>,
    pub(crate) item_key: Option<ItemKey>,
    pub(crate) related_collection: Option<String>,
    item_archive: Option<item_archive::Projection>,
    web_link_input: Option<web_link_input::Binding>,
    activity_window: Option<activity_rank::Window>,
    topics_item_discussion: bool,
    trusted_presentation: Option<String>,
    public_search: Option<Box<public_search::Binding>>,
    pub(crate) startup_description: String,
    pub(crate) startup_default: bool,
    pub(crate) numeric_item_path: Option<String>,
    pub(crate) presentation_style: Option<String>,
    pub(crate) current_stale_view: bool,
    pub(crate) minimum_display_revision: Option<std::num::NonZeroU64>,
    pub(crate) dialogs: BTreeMap<String, dialog::Binding>,
    child_bindings: BTreeMap<String, crate::template::ChildBinding>,
    private_space: bool,
    predict: bool,
    windows: Option<Vec<windows::WindowRead>>,
    equality_windows: Option<Vec<windows::EqualityRead>>,
    query_binding: Option<Box<query_binding::Definition>>,
    layouts: BTreeMap<String, collection_layout::Layout>,
    collection_inputs: collection_inputs::Inputs,
    attachment_view: Option<Box<chat_files::Projection>>,
    legacy_attachment_authority: bool,
    room_admission: Option<room_access::Admission>,
    room_directory: Option<Box<room_directory::Directory>>,
    retained_room_directory: bool,
    pub(crate) personal_room_source: Option<room_directory::Personal>,
    pub(crate) retained_personal_room_source: bool,
    legacy_room_authority: bool,
    layout_source: Value,
    text_layout: Option<(String, locked_text::Layout)>,
    mixed_layout: Option<(String, mixed_rows::Layout)>,
    field_lock: Option<Value>,
    predecessors: BTreeMap<String, upgrade::RetainedProgram>,
    observation: Option<Arc<scalar_observation::Observation>>,
    embedding: Option<embedding::Declaration>,
    civil_calendar: bool,
    boolean_undo: Option<Box<boolean_undo::Declaration>>,
    legacy_undo: bool,
    inferred_boolean_undo: bool,
}

impl Program {
    pub(crate) fn activity_paging_field(&self) -> Option<&'static str> {
        self.activity_window
            .as_ref()
            .map(activity_rank::Window::paging_field)
    }

    pub(crate) fn item_projection(&self) -> Option<Value> {
        self.item_key?;
        self.public_record.as_ref()?;
        let lookup = &self.display["publicRecordLookup"];
        let window = lookup["window"].as_str()?;
        let mut projection = json!({ "window": window, "fields": lookup["fields"] });
        let references = &self.display["publicReferenceLookup"];
        if self.reference_lookup.is_some() && references["window"] == window {
            projection["references"] = references["output"].clone();
        }
        let search = &self.display["publicSearchLookup"];
        if self.public_search.is_some() && search["window"] == window {
            projection["search"] = json!({
                "title": search["title"],
                "body": search["body"],
                "number": search["position"],
            });
        }
        Some(projection)
    }

    pub(crate) fn item_reference_view(&self) -> Option<Value> {
        let projection = self.item_projection()?;
        projection.get("references")?;
        projection.get("search")?;
        let binding = &self.display["publicReferenceLookup"];
        Some(json!({
            "links":binding["links"], "source":binding["sourceKey"],
            "target":binding["targetKey"], "targets":binding["output"],
            "additional": (self.topics_item_discussion || self.public_prose_references.is_some()).then(|| json!({
                "rows":"mentions", "key":"key", "title":"title", "position":"number",
            })),
        }))
    }

    fn has_authored_item_context(&self) -> bool {
        self.public_record
            .as_ref()
            .is_some_and(public_record::Lookup::supplies_detail_context)
            && self.public_edited_window.is_some()
            && self.public_item_window.is_some()
            && self.public_prose_references.is_some()
    }

    pub(crate) fn supports_public_search(&self) -> bool {
        self.public_search.is_some()
    }

    pub(crate) fn bind_item_detail_addon(&mut self, name: &str) -> Result<()> {
        if name != "topics-discussion-v1"
            || !topics_search::supported(self)
            || !matches!(self.item_key, Some(ItemKey::Number))
            || !self
                .public_record
                .as_ref()
                .is_some_and(|lookup| lookup.projects("topics", &["number", "title", "body"]))
            || !self
                .item_archive
                .as_ref()
                .is_some_and(|archive| archive.outputs("archive"))
        {
            return Err(Failure::new(409, "Invalid catalog item detail add-on"));
        }
        self.topics_item_discussion = true;
        Ok(())
    }

    pub(crate) fn supports_local_tool(&self, action: &str) -> bool {
        self.source.is_some()
            && !self.private_space
            && self.compiled.all_rows_visible()
            && self.child_bindings.is_empty()
            && self.compiled.has_local_tool_verb(action)
    }

    pub(crate) fn prediction_safe(&self) -> bool {
        !self.predict || self.compiled.all_rows_visible() && self.compiled.kept_flat_map().is_none()
    }

    pub(crate) fn export_schema(&self, field: &str) -> Option<BTreeMap<String, &'static str>> {
        if self.private_space || self.has_query_input() {
            return None;
        }
        self.compiled.public_export_schema(field)
    }

    pub(crate) fn with_collection_layouts(
        mut self,
        source: &str,
    ) -> std::result::Result<Self, String> {
        self.layouts = collection_layout::parse(source, &self.compiled)?;
        self.layout_source = serde_json::from_str(source).map_err(|error| error.to_string())?;
        if self.predict && !self.layouts.is_empty() {
            return Err("Browser prediction needs a complete snapshot".into());
        }
        Ok(self)
    }

    pub(crate) fn load(
        plan: Value,
        private_space: bool,
        predict: bool,
    ) -> std::result::Result<Self, String> {
        let digest = hash(plan.to_string().as_bytes());
        let compiled = CompiledPlan::compile(plan.clone())?;
        if private_space && compiled.has_scheduled_effects() {
            return Err("Scheduled effects require a public fixture workload".into());
        }
        let predict = predict
            && compiled.direct_nearest().is_none()
            && compiled.all_rows_visible()
            && !compiled.has_scheduled_effects()
            && !compiled.needs_host_allocations()
            && !compiled.needs_random_seed();
        Ok(Self {
            plan,
            compiled: Arc::new(compiled),
            digest,
            private_space,
            predict,
            windows: None,
            equality_windows: None,
            query_binding: None,
            layouts: BTreeMap::new(),
            collection_inputs: BTreeMap::new(),
            attachment_view: None,
            legacy_attachment_authority: false,
            room_admission: None,
            room_directory: None,
            retained_room_directory: false,
            personal_room_source: None,
            retained_personal_room_source: false,
            legacy_room_authority: false,
            layout_source: json!({}),
            text_layout: None,
            mixed_layout: None,
            field_lock: None,
            predecessors: BTreeMap::new(),
            observation: None,
            embedding: None,
            civil_calendar: false,
            boolean_undo: None,
            legacy_undo: false,
            inferred_boolean_undo: false,
            source_file: None,
            source: None,
            display: Arc::default(),
            session_plan: None,
            session_inputs: Vec::new(),
            session_transfers: BTreeMap::new(),
            reference_lookup: None,
            public_record: None,
            public_item_window: None,
            public_prose_references: None,
            public_edited_window: None,
            item_key: None,
            related_collection: None,
            item_archive: None,
            web_link_input: None,
            activity_window: None,
            topics_item_discussion: false,
            trusted_presentation: None,
            public_search: None,
            startup_description: String::new(),
            startup_default: false,
            numeric_item_path: None,
            presentation_style: None,
            current_stale_view: false,
            minimum_display_revision: None,
            dialogs: BTreeMap::new(),
            child_bindings: BTreeMap::new(),
        })
    }
}

pub(crate) fn hash(input: &[u8]) -> String {
    format!("{:x}", Sha256::digest(input))
}

pub(crate) struct Store {
    shared_views: SharedViews,
    image: image::PartitionImage,
    effect_fixture: Option<Arc<crate::effects::Fixture>>,
    rules: Arc<[crate::rules::Rule]>,
    db: Connection,
    writer: Writer,
    path: PathBuf,
    pub(crate) needs_reopen: bool,
    pub(crate) programs: BTreeMap<String, Program>,
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Change {
    pub(crate) workload: String,
    /// Empty for the shared local workspace; the Home partition is per principal.
    pub(crate) scope: String,
}

pub(crate) struct Turn {
    pub(crate) reply: Value,
    pub(crate) status: u16,
    pub(crate) change: Option<Change>,
}

// A test controller pauses one admitted turn while it owns its writer
// worker and a SQLite write transaction. The production build has no controller.
#[cfg(feature = "test-writer-hold")]
fn hold_test_writer(id: uuid::Uuid) -> std::io::Result<()> {
    use std::{io::Read, os::unix::net::UnixStream, time::Duration};

    if let Ok(target) = std::env::var("CF_ROW_TEST_WRITER_HOLD")
        && let Some((event, socket)) = target.split_once(' ')
        && event.parse::<uuid::Uuid>().ok() == Some(id)
    {
        let mut controller = UnixStream::connect(socket)?;
        controller.set_read_timeout(Some(Duration::from_secs(60)))?;
        controller.read_exact(&mut [0])?;
    }
    Ok(())
}

impl Store {
    fn writer_path(path: &Path) -> Result<PathBuf> {
        // Resolve directory and file symlinks so aliases share the writer lock.
        let path = if path.exists() {
            path.canonicalize().map_err(Failure::internal)?
        } else {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            parent.canonicalize().map_err(Failure::internal)?.join(
                path.file_name()
                    .ok_or_else(|| Failure::new(500, "Missing database filename"))?,
            )
        };
        #[cfg(unix)]
        if path.exists() {
            use std::os::unix::fs::MetadataExt;
            if path.metadata().map_err(Failure::internal)?.nlink() != 1 {
                return Err(Failure::new(
                    500,
                    "The row database has multiple hard links",
                ));
            }
        }
        Ok(path)
    }

    pub(crate) fn open(path: &Path, mut programs: BTreeMap<String, Program>) -> Result<Self> {
        let path = Self::writer_path(path)?;
        let lock = Writer::lock(&path)?;
        let mut db = Self::connection(&path)?;
        let writer = Writer::open(lock, &path, &mut db)?;
        {
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            lunch_period::adopt(&tx)?;
            for (workload, zone) in writer.calendar_timezones()? {
                civil_calendar::configure(&tx, &workload, &zone)?;
            }
            tx.commit()?;
        }
        installed::check_catalog(&db, &programs)?;
        installed::restore(&db, &mut programs)?;
        upgrade::restore_programs(&db, &mut programs)?;
        if let Some(program) = programs.get_mut("topics") {
            topics_search::bind_retained_reference_lookup(program)?;
            topics_search::install(&mut db, program)?;
        }

        {
            let tx = db.transaction()?;
            room_access::adopt_legacy(&tx, &programs)?;
            tx.commit()?;
        }
        for (name, program) in &mut programs {
            collection_layout::install(&mut db, name, &program.layouts)?;
            let tx = db.transaction()?;
            mixed_rows::install_program(&tx, name, program)?;
            locked_text::install_program(&tx, name, program)?;
            public_search::install(&tx, name, program)?;
            public_item_window::install(&tx, name, program)?;
            public_prose_references::install(&tx, name, program)?;
            public_edited_window::install(&tx, name, program)?;
            activity_rank::bind(&tx, name, program)?;
            if name == "topics" {
                topics_search::retire_legacy_index(&tx, program)?;
            }
            collection_inputs::bind(&tx, name, program)?;
            chat_files::bind(&tx, name, program)?;
            room_access::pin(&tx, name, program)?;
            tx.commit()?;
            program.install_windows(name, &db)?;
        }
        Ok(Self {
            db,
            writer,
            shared_views: SharedViews::new(),
            image: Default::default(),
            effect_fixture: None,
            rules: Arc::new([]),
            path,
            needs_reopen: false,
            programs,
        })
    }

    pub(crate) fn configure_effects(&mut self, fixture: Option<Arc<crate::effects::Fixture>>) {
        self.effect_fixture = fixture;
    }

    pub(crate) fn configure_rules(&mut self, rules: Arc<[crate::rules::Rule]>) {
        self.rules = rules;
    }

    fn shares_preparation(program: &Program, scope: &str, role: Role) -> bool {
        scope.is_empty()
            && !program.private_space
            && program.compiled.all_rows_visible()
            && program.equality_windows.is_none()
            && !program.has_query_input()
            && (role == Role::Writer || view_positions::selective(program, scope))
    }

    pub(crate) fn retain_shared_view(
        &self,
        name: &str,
        actor: &Session,
        instance: Option<InstanceId>,
    ) -> Option<ViewConsumer> {
        (instance.is_none()
            && self
                .programs
                .get(name)
                .is_some_and(|program| Self::shares_preparation(program, "", actor.role)))
        .then(|| self.shared_views.retain(name, actor.role))
    }

    pub(crate) fn view_cache_metrics(&self) -> Value {
        self.shared_views.metrics()
    }

    pub(crate) fn expire_parked_views(&self) {
        self.shared_views.expire();
    }

    pub(crate) fn wal_pressure(&self) -> Result<bool> {
        wal::under_pressure(&self.path)
    }

    pub(crate) fn has_shared_view_consumers(&self) -> bool {
        self.shared_views.has_consumers()
    }

    pub(crate) fn observe_peer_generation(
        &mut self,
        source: &str,
        resource: &str,
        generation: i64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        peer_generation::observe(&tx, source, resource, generation)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn public_export(
        &mut self,
        workload: &str,
        field: &str,
        expected_digest: &str,
        viewer: &str,
        measure: bool,
    ) -> Result<(i64, i64, Value)> {
        let program = self
            .programs
            .get(workload)
            .filter(|p| {
                !p.private_space && p.digest == expected_digest && !child_viewers::enabled(p)
            })
            .ok_or_else(|| Failure::new(404, "Unavailable export"))?;
        let window = program
            .windows
            .as_ref()
            .and_then(|ws| ws.iter().find(|w| w.output == field))
            .ok_or_else(|| Failure::new(404, "Unavailable export"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let revision = open_space(&tx, workload, "", program)?;
        let revision = actor_positions::revision(&tx, program, workload, "", "", revision)?;
        let generation = tx.query_row(
            "SELECT generation FROM writer_meta WHERE singleton=1",
            [],
            |r| r.get(0),
        )?;
        let inputs = if measure {
            let (inputs, cost) = windows::load_export(&tx, "", window)?;
            eprintln!(
                "row-peer-export examined={} steps={} fullscan={} sorts={} page-hits={} page-misses={}",
                cost.decoded,
                cost.steps,
                cost.fullscan,
                cost.sorts,
                cost.page_hits,
                cost.page_misses
            );
            inputs
        } else {
            windows::load(&tx, "", std::slice::from_ref(window))?
        };
        let rows = program
            .compiled
            .read_public_export(field, viewer, inputs)
            .map_err(Failure::internal)?;
        tx.commit()?;
        Ok((generation, revision, rows))
    }

    pub(crate) fn read_collection_thread_scoped(
        &mut self,
        name: &str,
        relation: &str,
        root: &str,
        actor: &Session,
        instance: Option<InstanceId>,
        bound: bool,
    ) -> Result<(Change, Value)> {
        let program = self
            .programs
            .get(name)
            .filter(|program| {
                !program.private_space
                    && !child_viewers::enabled(program)
                    && program.layouts.contains_key(relation)
                    && (!bound || program.related_collection.as_deref() == Some(relation))
            })
            .ok_or_else(|| Failure::new(404, "Unavailable collection"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let room = instance_scope(&tx, &self.programs, name, actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let revision = open_space(&tx, name, scope, program)?;
        let (revision, time, _) = read_time(&tx, name, scope, program, revision)?;
        let mut inputs = collection_layout::load_thread(&tx, name, scope, relation, root, bound)?;
        collection_inputs::attach(
            &tx,
            name,
            scope,
            program,
            &actor.id,
            &mut inputs,
            if bound {
                collection_inputs::Extent::Related
            } else {
                collection_inputs::Extent::Selected
            },
        )?;
        let request = json!({
            "op":"read","actor":{"id":actor.id,"role":actor.role.wire()},"snapshot":inputs,"time":time
        });
        let mut view = if bound {
            program
                .compiled
                .read_related_view(relation, collection_layout::THREAD_ROWS, request)
                .map_err(Failure::internal)?
        } else {
            let mut result = program.compiled.evaluate(request);
            require_success(&result)?;
            result["view"].take()
        };
        chat_files::project(&tx, name, scope, program, &mut view)?;
        let revision = actor_positions::revision(&tx, program, name, scope, &actor.id, revision)?;
        let change = Change {
            workload: name.into(),
            scope: scope.into(),
        };
        tx.commit()?;
        let mut response = json!({"revision":revision,"view":view});
        if bound {
            response["binding"] = json!({
                "actor":actor,"workload":name,"relation":relation,"root":root,
                "instance":instance.map(|id| id.to_string()),"digest":program.digest,
            });
        }
        if bound && serde_json::to_vec(&response)?.len() > 1024 * 1024 {
            return Err(Failure::new(413, "Related record projection is too large"));
        }
        Ok((change, response))
    }

    pub(crate) fn authorize_related_scope(
        &mut self,
        name: &str,
        relation: &str,
        digest: &str,
        actor: &Session,
        instance: Option<InstanceId>,
        expected: &Change,
    ) -> Result<()> {
        let program = self
            .programs
            .get(name)
            .filter(|program| {
                program.digest == digest && program.related_collection.as_deref() == Some(relation)
            })
            .ok_or_else(|| Failure::new(404, "Unavailable collection"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let room = instance_scope(&tx, &self.programs, name, actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        if expected.workload != name || expected.scope != scope {
            return Err(Failure::new(404, "Unavailable collection"));
        }
        drop(tx);
        debug_assert!(!program.private_space);
        Ok(())
    }

    pub(crate) fn configure_calendar(
        &mut self,
        workload: &str,
        zone: &str,
        legacy: bool,
    ) -> Result<()> {
        if !self
            .programs
            .get(workload)
            .is_some_and(|program| legacy || program.civil_calendar)
        {
            return Err(Failure::new(
                404,
                "No declared civil calendar for this workload",
            ));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        civil_calendar::configure(&tx, workload, zone)?;
        self.writer.remember_calendar_timezone(workload, zone)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn uses_day_clock(&self, workload: &str) -> bool {
        self.programs
            .get(workload)
            .is_some_and(|program| program.compiled.view_inputs().time_bucket)
    }

    pub(crate) fn clock_days(&self, scopes: Vec<Change>) -> Result<Vec<(Change, i64)>> {
        let now = view_clock::host_millis()?;
        scopes
            .into_iter()
            .filter(|scope| self.uses_day_clock(&scope.workload))
            .map(|scope| {
                let program = &self.programs[&scope.workload];
                let day = if program.civil_calendar {
                    let clock = civil_calendar::Clock::load(&self.db, &scope.workload)?;
                    view_clock::day_start(
                        &self.db,
                        &scope.workload,
                        &scope.scope,
                        clock.date_at(now)?,
                    )?
                } else {
                    view_clock::day_start(&self.db, &scope.workload, &scope.scope, now)?
                };
                Ok((scope, day))
            })
            .collect()
    }

    pub(crate) fn public_record(&mut self, workload: &str, key: &str) -> Result<Value> {
        let program = self
            .programs
            .get(workload)
            .ok_or_else(public_record::unknown)?;
        let lookup = program
            .public_record
            .as_ref()
            .ok_or_else(public_record::unknown)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let saved = lookup.read(&tx, workload, program, key)?;
        tx.commit()?;
        Ok(json!({"ok":true,"record":saved.projection}))
    }

    pub(crate) fn item_child_paging(&self, workload: &str) -> bool {
        self.programs.get(workload).is_some_and(|program| {
            crate::template::item_children_spec(&program.display["template"]).is_some()
        })
    }

    pub(crate) fn item_detail_page(
        &mut self,
        workload: &str,
        key: &str,
        actor: &Session,
        page: Option<u32>,
    ) -> Result<Value> {
        let program = self
            .programs
            .get(workload)
            .ok_or_else(public_record::unknown)?;
        let format = program.item_key.ok_or_else(public_record::unknown)?;
        if !format.valid(key) {
            return Err(public_record::unknown());
        }
        let lookup = program
            .public_record
            .as_ref()
            .ok_or_else(public_record::unknown)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let mut saved = lookup.read(&tx, workload, program, key)?;
        let page = page
            .map(|requested| {
                item_children::Plan::for_program(program)?
                    .ok_or_else(|| Failure::new(404, "Unknown item collection"))?
                    .page(&tx, workload, key, program, requested)
            })
            .transpose()?;
        if let Some(projection) = &program.item_archive {
            projection.attach(
                &tx,
                workload,
                key,
                &mut saved.projection,
                page.as_ref()
                    .map(|page| page.archives.as_slice())
                    .unwrap_or_default(),
            )?;
        }
        let mut item = Value::Object(saved.projection);
        lookup.project_detail_context(&tx, workload, program, actor, &saved.source, &mut item)?;
        if let Some(window) = &program.public_item_window {
            window.attach(&tx, workload, key, actor.role, &mut item)?;
        }
        if program.topics_item_discussion && !program.has_authored_item_context() {
            topics_search::enrich_detail(
                &tx,
                program,
                key,
                actor,
                &saved.source,
                &mut item,
                page.as_ref().and_then(|page| page.discussion),
            )?;
        }
        if let Some(window) = &program.public_edited_window {
            window.attach(
                &tx,
                workload,
                key,
                page.as_ref().and_then(|page| page.edited),
                &mut item,
            )?;
        }
        if let Some(prose) = &program.public_prose_references {
            prose.attach(&tx, workload, &mut item)?;
        }
        tx.commit()?;
        if let Some(page) = page {
            let stamp = hash(json!([&item, &page.metadata]).to_string().as_bytes());
            Ok(json!({"ok":true,"item":item,"actor":actor,"stamp":stamp,"childPage":page.metadata}))
        } else {
            let stamp = hash(item.to_string().as_bytes());
            Ok(json!({"ok":true,"item":item,"actor":actor,"stamp":stamp}))
        }
    }

    pub(crate) fn topic_detail(&mut self, key: &str, actor: &Session) -> Result<Value> {
        let program = self
            .programs
            .get("topics")
            .ok_or_else(|| Failure::new(404, "Unknown topic"))?;
        if program.has_authored_item_context() {
            let mut reply = self
                .item_detail_page("topics", key, actor, None)
                .map_err(|error| {
                    if error.status.as_u16() == 404 {
                        Failure::new(404, "Unknown topic")
                    } else {
                        error
                    }
                })?;
            return Ok(
                json!({"ok":true,"topic":reply["item"].take(),"stamp":reply["stamp"].take()}),
            );
        }
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let output = topics_search::detail(&tx, program, key, actor)?;
        tx.commit()?;
        Ok(output)
    }

    pub(crate) fn update_public_search(
        &mut self,
        workload: &str,
        window: &mut PublicSearchWindow,
    ) -> Result<Value> {
        let program = self
            .programs
            .get(workload)
            .ok_or_else(public_search::unknown)?;
        self.writer.check_epoch(&self.db)?;
        let mut reply = window.update(&mut self.db, workload, program)?;
        if let (Some(rank), Some(search)) = (&program.activity_window, &program.public_search) {
            rank.project_search(&self.db, workload, search, &mut reply)?;
        } else if workload == "topics" && topics_search::supported(program) {
            topics_search::enrich_search(&self.db, program, &mut reply)?;
        }
        item_archive::project_search(&self.db, workload, program, &mut reply)?;
        Ok(reply)
    }

    pub(crate) fn set_activity_page(
        &mut self,
        workload: &str,
        actor: &Session,
        shown: i64,
    ) -> Result<bool> {
        let window = self
            .programs
            .get(workload)
            .and_then(|program| program.activity_window.as_ref())
            .ok_or_else(|| Failure::new(404, "No checked activity window"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let changed = window.set_limit(&tx, workload, &actor.id, shown)?;
        tx.commit()?;
        Ok(changed)
    }

    pub(crate) fn set_topic_card_limit(&mut self, actor: &Session, shown: i64) -> Result<bool> {
        let program = self
            .programs
            .get("topics")
            .filter(|p| topics_search::supported(p))
            .ok_or_else(|| Failure::new(404, "Topics paging is unavailable"))?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let changed = match &program.activity_window {
            Some(window) => window.set_limit(&tx, "topics", &actor.id, shown)?,
            None => topics_activity::set_card_limit(&tx, &actor.id, shown)?,
        };
        tx.commit()?;
        Ok(changed)
    }

    pub(crate) fn search_public(
        &mut self,
        workload: &str,
        input: &str,
        prefix: bool,
    ) -> Result<Value> {
        let program = self
            .programs
            .get(workload)
            .ok_or_else(public_search::unknown)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let mut output = public_search::read(&tx, workload, program, input, prefix)?;
        if let (Some(rank), Some(search)) = (&program.activity_window, &program.public_search) {
            rank.project_search(&tx, workload, search, &mut output)?;
        } else if workload == "topics" && topics_search::supported(program) {
            topics_search::enrich_search(&tx, program, &mut output)?;
        }
        item_archive::project_search(&tx, workload, program, &mut output)?;
        tx.commit()?;
        Ok(output)
    }

    pub(crate) fn reopen(&mut self) -> Result<()> {
        self.db = Self::connection(&self.path)?;
        self.shared_views.clear();
        self.image = Default::default();
        self.needs_reopen = false;
        Ok(())
    }

    fn connection(path: &Path) -> Result<Connection> {
        let mut db = Connection::open(path)?;
        wal::configure_writer(&db)?;
        commonfabric_core_store::search::register(&db)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: u32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let (tables, known): (u32,u32) = db.query_row(
            "SELECT count(*),count(CASE WHEN name IN ('sessions','spaces','rows','receipts') THEN 1 END)
             FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [], |r| Ok((r.get(0)?,r.get(1)?))
        )?;
        if version > row_storage::ITEM_ARCHIVE_SCHEMA_VERSION || (tables > 0 && known != 4) {
            return Err(Failure::new(500, "Unsupported row database format"));
        }
        attachment_migration::require_unified(&db)?;
        item_archive::require_canonical(&db)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA fullfsync=ON;
             PRAGMA checkpoint_fullfsync=ON;
             PRAGMA foreign_keys=ON;",
        )?;
        // A new space installs all base tables under one durable commit.
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions(
               token_hash TEXT PRIMARY KEY, actor TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS spaces(
               workload TEXT NOT NULL, scope TEXT NOT NULL, plan_hash TEXT NOT NULL,
               revision INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS rows(
               workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL,
               row_key TEXT NOT NULL, body TEXT NOT NULL,
               PRIMARY KEY(workload,scope,relation,row_key),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS event_batches(
               sequence INTEGER PRIMARY KEY, workload TEXT NOT NULL, scope TEXT NOT NULL,
               events TEXT NOT NULL, prior_rows TEXT NOT NULL,
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS space_mints(
               workload TEXT NOT NULL, scope TEXT NOT NULL, secret BLOB NOT NULL CHECK(length(secret)=32),
               PRIMARY KEY(workload,scope), FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );
             CREATE TABLE IF NOT EXISTS receipts(
               workload TEXT NOT NULL, scope TEXT NOT NULL, actor TEXT NOT NULL,
               event_id TEXT NOT NULL, request TEXT NOT NULL, status INTEGER NOT NULL,
               response TEXT NOT NULL, PRIMARY KEY(workload,scope,actor,event_id),
               FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
             );",
        )?;
        boolean_undo::install(&tx)?;
        scalar_observation::install_schema(&tx)?;
        crate::effects::tools::install(&tx)?;
        embedding::install(&tx)?;
        if version == 0 {
            tx.execute_batch(
                "ALTER TABLE receipts RENAME TO legacy_receipts;
                CREATE TABLE receipts(
                  workload TEXT NOT NULL, scope TEXT NOT NULL, actor TEXT NOT NULL,
                  action TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
                  status INTEGER NOT NULL, response TEXT NOT NULL,
                  ingress BLOB UNIQUE CHECK(ingress IS NULL OR length(ingress)=8),
                  PRIMARY KEY(workload,scope,actor,action,event_id),
                  FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
                );
                INSERT INTO receipts SELECT workload,scope,actor,json_extract(request,'$[0]'),
                    event_id,request,status,response,NULL FROM legacy_receipts;
                DROP TABLE legacy_receipts;
                PRAGMA user_version=1;",
            )?;
        }
        let accepts_null_revision = tx.query_row(
            "SELECT \"notnull\"=0 FROM pragma_table_info('spaces') WHERE name='revision'",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if accepts_null_revision {
            tx.execute("UPDATE spaces SET revision=0 WHERE revision IS NULL", [])?;
        }
        session_role::install(&tx)?;
        period_carry::install(&tx)?;
        lunch_period::install(&tx)?;
        civil_calendar::install(&tx)?;
        view_clock::install(&tx)?;
        room_access::install(&tx)?;
        item_archive::install(&tx)?;
        activity_rank::install(&tx)?;
        window_pager::install(&tx)?;
        chat_files::install(&tx)?;
        upgrade::install(&tx)?;
        transform::install(&tx)?;
        peer_generation::install(&tx)?;
        public_rules::install(&tx)?;
        row_storage::install(&tx)?;
        kept_rows::install(&tx)?;
        actor_positions::install(&tx)?;
        child_viewers::install(&tx)?;
        source_debug::install(&tx)?;
        view_positions::install(&tx)?;
        nearest::install(&tx)?;
        commonfabric_core_store::labels::install_schema(&tx).map_err(Failure::internal)?;
        commonfabric_core_store::effects::install_schema(&tx).map_err(Failure::internal)?;
        effects::install_scheduled(&tx)?;
        dialog::install(&tx)?;
        collection_layout::install_schema(&tx)?;
        collection_inputs::install_schema(&tx)?;
        query_binding::install(&tx)?;
        tx.commit()?;
        Ok(db)
    }

    pub(crate) fn principal(&self, cookie: Option<&str>) -> Result<Option<Session>> {
        session_role::lookup(&self.db, cookie)
    }

    pub(crate) fn register_session(&self, role: Role) -> Result<(Session, String)> {
        session_role::register(&self.db, role)
    }

    #[cfg(test)]
    pub(crate) fn register(&self) -> Result<(String, String)> {
        let (actor, cookie) = self.register_session(Role::Writer)?;
        Ok((actor.id, cookie))
    }

    pub(crate) fn same_space(&self, first: &Admission, next: &Admission) -> bool {
        let public = self
            .programs
            .get(&first.event.workload)
            .is_some_and(|program| !program.private_space && first.event.instance.is_none());
        first.event.workload == next.event.workload
            && first.event.instance == next.event.instance
            && (public || first.token == next.token)
    }

    #[cfg(test)]
    pub(crate) fn read(
        &mut self,
        name: &str,
        actor: &str,
        instance: Option<InstanceId>,
    ) -> Result<Turn> {
        self.read_as(
            name,
            &Session {
                id: actor.to_owned(),
                role: Role::Writer,
            },
            instance,
        )
    }

    pub(crate) fn read_as(
        &mut self,
        name: &str,
        actor: &Session,
        instance: Option<InstanceId>,
    ) -> Result<Turn> {
        self.read_scoped(name, actor, instance)
            .map(|(_, turn)| turn)
    }

    pub(crate) fn read_scoped(
        &mut self,
        name: &str,
        actor: &Session,
        instance: Option<InstanceId>,
    ) -> Result<(Change, Turn)> {
        self.read_scoped_with_image(name, actor, instance, None)
    }

    pub(crate) fn demand_view_image(
        &self,
        name: &str,
        actor: &Session,
        instance: Option<InstanceId>,
    ) -> Result<Option<image::Demand>> {
        let program = self
            .programs
            .get(name)
            .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
        if program.observation.is_some()
            || program.embedding.is_some()
            || program.compiled.direct_nearest().is_some()
            || program.compiled.kept_flat_map().is_some()
            || !program.layouts.is_empty()
            || program.windows.is_some()
            || program.equality_windows.is_some()
            || program.has_query_input()
            || instance.is_some()
        {
            return Ok(None);
        }
        let scope = if program.private_space {
            actor.id.as_str()
        } else {
            ""
        };
        let Some(demand) = image::Demand::current(&self.db, name, scope)? else {
            return Ok(None);
        };
        if self.image.covers(&demand)
            || (Self::shares_preparation(program, scope, actor.role)
                && self.shared_views.covers(
                    name,
                    actor.role,
                    &view_positions::current(
                        &self.db,
                        program,
                        name,
                        scope,
                        demand.revision(),
                        None,
                    )?,
                ))
        {
            return Ok(None);
        }
        Ok(Some(demand))
    }

    pub(crate) fn read_scoped_with_image(
        &mut self,
        name: &str,
        actor: &Session,
        instance: Option<InstanceId>,
        candidate: Option<ImageCandidate>,
    ) -> Result<(Change, Turn)> {
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let room = instance_scope(&tx, &self.programs, name, actor, instance)?;
        if let Some(program) = self.programs.get(name)
            && let Some(binding) = &program.embedding
        {
            let profile = self
                .effect_fixture
                .as_ref()
                .and_then(|fixture| fixture.embedding.as_ref());
            let result = self
                .shared_views
                .read_embedding(&tx, name, program, binding, actor, profile)?;
            if let Err(error) = tx.commit() {
                self.shared_views.discard_nearest();
                return Err(error.into());
            }
            return Ok(result);
        }
        let scope = room.as_ref().map(|(scope, _)| scope.as_str());
        let mut image = self.image.clone();
        let mut prefetched = None;
        if let Some(candidate) = candidate {
            let scope = scope.unwrap_or_else(|| {
                if self
                    .programs
                    .get(name)
                    .is_some_and(|program| program.private_space)
                {
                    &actor.id
                } else {
                    ""
                }
            });
            if let Some((root, snapshot)) = candidate.accept(&tx, name, scope)? {
                image = root;
                prefetched = Some(snapshot);
            }
        }
        let mut result = read_view(
            &tx,
            &self.programs,
            name,
            actor,
            scope,
            Some((&mut self.shared_views, &mut image, prefetched)),
        )?;
        if let Some((_, title)) = room {
            result.1.reply["view"]["roomTitle"] = json!(title);
        }
        if let Err(error) = tx.commit() {
            self.shared_views.remove(name);
            self.shared_views.discard_nearest();
            return Err(error.into());
        }
        self.image = image;
        Ok(result)
    }

    /// Process one space's arrivals in order. A store failure rolls back
    /// earlier events in the transaction before any response is released.
    pub(crate) fn submit(&mut self, batch: &[Admission]) -> Result<Vec<Result<Turn>>> {
        self.submit_inner(batch, None)
    }

    pub(crate) fn submit_local(
        &mut self,
        admission: &Admission,
        input: &crate::sequencer::HostInput,
    ) -> Result<Vec<Result<Turn>>> {
        self.submit_inner(std::slice::from_ref(admission), Some(input))
    }

    fn submit_inner(
        &mut self,
        batch: &[Admission],
        input: Option<&crate::sequencer::HostInput>,
    ) -> Result<Vec<Result<Turn>>> {
        let actors = batch
            .iter()
            .map(|entry| {
                let session = match &entry.incoming {
                    Some(delivery) => crate::session_role::lookup_actor(&self.db, &delivery.actor),
                    None => self.principal(entry.token.as_deref()),
                };
                session.map(|session| {
                    let actor =
                        session.ok_or_else(|| Failure::new(401, "Open a local session first"))?;
                    actor.require_writer()?;
                    Ok(actor)
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let admitted = actors
            .iter()
            .zip(batch)
            .filter(|(actor, entry)| actor.is_ok() || entry.incoming.is_some())
            .count();
        if admitted == 0 {
            return Ok(actors
                .into_iter()
                .map(|actor| actor.map(|_| unreachable!()))
                .collect());
        }
        self.writer.prepare(&mut self.db, admitted)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        #[cfg(feature = "test-writer-hold")]
        hold_test_writer(batch[0].event.id).map_err(Failure::internal)?;
        let mut outcomes = Vec::with_capacity(batch.len());
        let mut log = BatchLog::with_image(self.image.clone());
        for (admission, actor) in batch.iter().zip(actors) {
            if let Some(delivery) = &admission.incoming
                && let Some(retained) = public_rules::retained(&tx, delivery)?
            {
                outcomes.push(Ok(retained));
                continue;
            }
            let event = &admission.event;
            let outcome = actor.and_then(|actor| {
                let scope =
                    instance_scope(&tx, &self.programs, &event.workload, &actor, event.instance)?;
                let program = self
                    .programs
                    .get(&event.workload)
                    .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
                let scope = scope
                    .as_ref()
                    .map(|(scope, _)| scope.as_str())
                    .unwrap_or(if program.private_space { &actor.id } else { "" });
                if admission.incoming.is_some()
                    && (!scope.is_empty() || !public_rules::is_public(program))
                {
                    return Err(Failure::new(
                        403,
                        "Public rule target requires a public workload",
                    ));
                }
                if let Some(fence) = &admission.fence {
                    if event.instance.is_some()
                        || program.private_space
                        || !program.compiled.all_rows_visible()
                    {
                        return Err(Failure::new(403, "Fenced events require a public workload"));
                    }
                    if !fence.fresh() {
                        return Err(Failure::new(409, "Freshness confirmation expired"));
                    }
                }
                apply_event(
                    &tx,
                    program,
                    scope,
                    &actor,
                    admission,
                    CommitResources {
                        log: &mut log,
                        writer: &mut self.writer,
                        fixture: self.effect_fixture.as_deref(),
                        rules: &self.rules,
                        input,
                    },
                )
            });
            let outcome = match &admission.incoming {
                Some(delivery) => {
                    let turn = public_rules::retain(&tx, delivery, outcome)?;
                    log.retain_rule_receipt();
                    Ok(turn)
                }
                None => outcome,
            };
            match outcome {
                Err(error) if error.status.is_server_error() || admission.fence.is_some() => {
                    return Err(error);
                }
                other => outcomes.push(other),
            }
        }
        self.image = log.commit(tx)?;
        if let Some(fixture) = &self.effect_fixture
            && outcomes.iter().any(|turn| {
                turn.as_ref()
                    .is_ok_and(|turn| turn.reply["effectId"].is_string())
            })
        {
            fixture.wake_scheduled();
        }
        if let Some(change) = outcomes
            .iter()
            .find_map(|outcome| outcome.as_ref().ok()?.change.as_ref())
            && change.scope.is_empty()
            && self
                .programs
                .get(&change.workload)
                .is_none_or(|program| !view_positions::selective(program, &change.scope))
        {
            self.shared_views.remove(&change.workload);
        }
        Ok(outcomes)
    }
}

fn instance_scope(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    actor: &Session,
    instance: Option<InstanceId>,
) -> Result<Option<(String, String)>> {
    let Some(id) = instance else { return Ok(None) };
    let program = programs
        .get(name)
        .ok_or_else(|| Failure::new(404, "Unknown instance"))?;
    if let InstanceId::Shared(room) = id {
        return room_access::admitted(tx, name, program, actor, room).map(Some);
    }
    let key = id.to_string();
    let title = room_directory::personal_title(tx, programs, name, program, actor, &key)?
        .ok_or_else(|| Failure::new(404, "Unknown instance"))?;
    Ok(Some((format!("{}/{id}", actor.id), title)))
}

fn read_time(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    program: &Program,
    revision: i64,
) -> Result<(i64, Option<i64>, Option<civil_calendar::Clock>)> {
    if program.civil_calendar {
        let (revision, clock) =
            civil_calendar::observe(tx, workload, scope, view_clock::host_millis()?, revision)?;
        Ok((revision, Some(clock.day_start), Some(clock)))
    } else if program.compiled.view_inputs().time_bucket {
        let (revision, time) =
            view_clock::observe(tx, workload, scope, revision, view_clock::host_millis()?)?;
        Ok((revision, Some(time), None))
    } else {
        Ok((revision, None, None))
    }
}

fn read_view(
    tx: &Transaction<'_>,
    programs: &BTreeMap<String, Program>,
    name: &str,
    actor: &Session,
    instance: Option<&str>,
    cache: Option<(&mut SharedViews, &mut image::PartitionImage, Option<Value>)>,
) -> Result<(Change, Turn)> {
    let program = programs
        .get(name)
        .ok_or_else(|| Failure::new(404, "Unknown workload"))?;
    if let Some(observation) = &program.observation {
        return observation.read(tx, name, actor);
    }
    let scope = instance.unwrap_or(if program.private_space { &actor.id } else { "" });
    if !program.session_inputs.is_empty() {
        upgrade::session_state::require_plain_scope(tx, scope)?;
    }
    let revision = open_space(tx, name, scope, program)?;
    let (revision, time, clock) = read_time(tx, name, scope, program, revision)?;
    let context = json!(actor);
    if program.compiled.direct_nearest().is_some() {
        let revision = nearest::visible_revision(tx, name, scope, program, &actor.id, revision)?;
        let view = if let Some((shared, _, _)) = cache {
            shared.read_nearest(tx, name, scope, program, &actor.id)?
        } else {
            nearest::read(
                tx,
                name,
                scope,
                program,
                &actor.id,
                &mut nearest::Cache::default(),
            )?
        };
        return Ok((
            Change {
                workload: name.into(),
                scope: scope.into(),
            },
            Turn {
                status: 200,
                change: None,
                reply: json!({"ok":true,"revision":revision,"view":view,"actor":context}),
            },
        ));
    }
    if let Some(map) = program.compiled.kept_flat_map() {
        let view = kept_rows::read(tx, &map, name, scope, &actor.id)?;
        let revision = kept_rows::revision(tx, &map, name, scope, &actor.id)?;
        return Ok((
            Change {
                workload: name.into(),
                scope: scope.into(),
            },
            Turn {
                status: 200,
                change: None,
                reply: json!({"ok":true,"revision":revision,"view":view,"actor":context}),
            },
        ));
    }
    let predict = program.predict && actor.role == Role::Writer;
    let (prepared, image, prefetched) = match cache {
        Some((prepared, image, prefetched)) => (Some(prepared), Some(image), prefetched),
        None => (None, None, None),
    };
    let shared = prepared.filter(|_| Store::shares_preparation(program, scope, actor.role));
    let local_inputs = || {
        if !program.layouts.is_empty() {
            let mut selected = collection_layout::load(tx, name, scope, &program.layouts)?;
            collection_inputs::attach(
                tx,
                name,
                scope,
                program,
                &actor.id,
                &mut selected,
                collection_inputs::Extent::Board,
            )?;
            return Ok(selected);
        }
        if let Some(windows) = &program.equality_windows {
            return windows::load_equalities(tx, name, scope, &actor.id, windows);
        }
        match &program.windows {
            Some(windows) => windows::load(tx, scope, windows),
            None => match (prefetched, image) {
                (Some(snapshot), _) => Ok(snapshot),
                (None, Some(image)) => image.snapshot(tx, name, scope, revision),
                (None, None) => snapshot(tx, name, scope),
            },
        }
    };
    let view_inputs = || {
        let mut selected = local_inputs()?;
        query_binding::attach(tx, programs, name, scope, &actor.id, &mut selected)?;
        Ok::<_, Failure>(selected)
    };
    let mut output = if let Some(cache) = shared {
        let stamp = view_positions::current(tx, program, name, scope, revision, time)?;
        if let Some(prepared) = cache.get(name, actor.role, &stamp) {
            prepared.read(&actor.id, actor.role.wire(), predict)
        } else {
            // The stamp and immutable inputs belong to this same SQLite snapshot.
            let prepared = program
                .compiled
                .prepare_timed_view(view_inputs()?, actor.role.wire(), time)
                .map_err(Failure::internal)?;
            let output = prepared.read(&actor.id, actor.role.wire(), predict);
            cache.insert(name, actor.role, stamp, prepared);
            output
        }
    } else {
        program
            .compiled
            .evaluate(json!({"op":"read","snapshot":view_inputs()?,"actor":context,"time":time}))
    };
    require_success(&output)?;
    let mut view = output["view"].take();
    upgrade::session_state::check_extent(&program.session_inputs, &view)?;
    if let Some(directory) = &program.room_directory {
        directory.project(tx, program, actor, &mut view)?;
    }
    if let Some(clock) = clock {
        view["period"] = clock.metadata()?;
    }
    chat_files::project(tx, name, scope, program, &mut view)?;
    if chat_files::composing_supported(tx, program)? {
        view["composeFiles"] = json!(true);
    }
    attach_child_bindings(tx, name, scope, actor, program, &mut view)?;
    if scope.is_empty()
        && let Some(window) = &program.activity_window
    {
        window.project(tx, name, &actor.id, &mut view)?;
    } else if name == "topics" && scope.is_empty() && topics_activity::supported(program) {
        let (topics, paging) = topics_activity::board(tx, &actor.id)?;
        view["topics"] = json!(topics);
        view["topicPaging"] = paging;
    }
    if scope.is_empty() {
        item_archive::project_board(tx, name, program, &mut view)?;
    }
    if let Some(lookup) = &program.reference_lookup {
        lookup.project(tx, name, scope, &mut view)?;
    }
    let revision = child_viewers::revision(tx, program, name, scope, actor, revision)?;
    let revision = actor_positions::revision(tx, program, name, scope, &actor.id, revision)?;
    let mut reply = json!({"ok":true,"revision":revision,"view":view,"actor":context});
    if predict {
        reply["prediction"] = json!({
            "actor":context,"digest":program.digest,"snapshot":output["snapshot"].take()
        });
        if let Some(time) = time {
            reply["prediction"]["time"] = json!(time);
        }
    } else if actor.role == Role::Writer
        && instance.is_none()
        && scope.is_empty()
        && !program.private_space
        && program.source_file.is_none()
        && program.source.is_some()
        && program.layouts.is_empty()
        && program.windows.is_none()
        && program.equality_windows.is_none()
        && !program.has_query_input()
        && program.child_bindings.is_empty()
        && !program.compiled.needs_random_seed()
        && let Some(held) = program.compiled.held_row_prediction()
        && reply["view"][&held.output]
            .as_array()
            .is_some_and(|rows| rows.len() <= 128)
    {
        // The confirmed view already has every row and every field needed
        // by these bindings. Keep a single copy in the frame.
        reply["prediction"] = json!({
            "actor": context,
            "held": {
                "digest": program.digest,
                "output": held.output,
                "relation": held.relation,
                "actions": held.actions,
            }
        });
    }
    Ok((
        Change {
            workload: name.into(),
            scope: scope.into(),
        },
        Turn {
            reply,
            status: 200,
            change: None,
        },
    ))
}

struct CommitResources<'a> {
    log: &'a mut BatchLog,
    writer: &'a mut Writer,
    fixture: Option<&'a crate::effects::Fixture>,
    rules: &'a [crate::rules::Rule],
    input: Option<&'a crate::sequencer::HostInput>,
}

fn child_cause_key(actor: &Session, key: &str, placement: Option<(&str, &str)>) -> Vec<u16> {
    let cause = match placement {
        None => child_viewers::key(&actor.id, key),
        Some((parent, placement)) => json!([actor.id, key, parent, placement]).to_string(),
    };
    cause.encode_utf16().collect()
}

fn child_placement<'a>(
    binding: &crate::template::ChildParent,
    row: &'a Map<String, Value>,
) -> Option<(&'a str, &'a str)> {
    let parent = row.get(&binding.field)?.as_str()?;
    let placement = row.get(&binding.placement)?.as_str()?;
    (!parent.is_empty() && parent.len() <= 512 && !placement.is_empty() && placement.len() <= 512)
        .then_some((parent, placement))
}

fn attach_child_bindings(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    actor: &Session,
    program: &Program,
    view: &mut Value,
) -> Result<()> {
    if program.child_bindings.is_empty() {
        return Ok(());
    }
    let secret = if actor.role == Role::Writer {
        stored_space_secret(tx, name, scope)?
    } else {
        None
    };
    let mint = secret.as_ref().map(SpaceIdentity::new);
    for binding in crate::template::child_occurrences(&program.child_bindings) {
        let site = SiteId(binding.site_id);
        let parent_keys = binding.parent.as_ref().map(|parent| {
            view[&parent.collection]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| row["$key"].as_str().map(str::to_owned))
                .collect::<std::collections::BTreeSet<_>>()
        });
        let Some(rows) = view[&binding.collection].as_array_mut() else {
            continue;
        };
        let keys = rows
            .iter()
            .map(|row| {
                row["$key"]
                    .as_str()
                    .ok_or_else(|| Failure::internal("Missing child row key"))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut values = BTreeMap::<String, Map<String, Value>>::new();
        let per_user = binding.state.as_ref().is_some_and(|state| state.per_user);
        if let Some(state) = &binding.state {
            let mut read = tx.prepare_cached(
                "SELECT row_key,body FROM row_values
                 WHERE workload=?1 AND scope=?2 AND relation=?3
                   AND row_key IN (SELECT value FROM json_each(?4))
                   AND json_extract(body,'$.issuer')=?5",
            )?;
            let mut selected = read.query(params![
                name,
                scope,
                state.relation,
                if per_user {
                    serde_json::to_string(
                        &keys
                            .iter()
                            .map(|key| child_viewers::key(&actor.id, key))
                            .collect::<Vec<_>>(),
                    )?
                } else {
                    serde_json::to_string(&keys)?
                },
                actor.id
            ])?;
            while let Some(row) = selected.next()? {
                values.insert(
                    row.get(0)?,
                    serde_json::from_str(row_storage::text(row, 1)?)?,
                );
            }
        }
        for row in rows {
            let placement = if let Some(parent) = &binding.parent {
                let position = row.as_object().and_then(|row| child_placement(parent, row));
                let Some((key, placement)) = position.filter(|(key, _)| {
                    parent_keys.as_ref().is_some_and(|keys| keys.contains(*key))
                }) else {
                    continue;
                };
                Some((key, placement))
            } else {
                None
            };
            let key = row["$key"]
                .as_str()
                .ok_or_else(|| Failure::internal("Missing child row key"))?;
            let saved = if per_user {
                values.remove(&child_viewers::key(&actor.id, key))
            } else {
                values.remove(key)
            };
            let token = if let Some(mint) = &mint {
                let cause_key = child_cause_key(actor, key, placement);
                Some(mint.mint(&Cause::Derived {
                    site,
                    from: Derivation::Group(IdentityKey::String(&cause_key)),
                }))
            } else {
                None
            };
            if let Some(state) = &binding.state {
                for (field, default) in &state.defaults {
                    row[field] = saved
                        .as_ref()
                        .and_then(|value| value.get(field))
                        .unwrap_or(default)
                        .clone();
                }
            }
            if let Some(token) = token {
                row["$childBindings"][&binding.site] = json!(token.to_string());
            }
        }
    }
    Ok(())
}

// Retiring an owner removes its sparse same-scope state in the ordinary
// durable patch batch. A filter change leaves both occurrences intact.
fn retire_children(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    program: &Program,
    patches: &mut Value,
) -> Result<()> {
    if !program
        .child_bindings
        .values()
        .any(|binding| binding.state.is_some())
    {
        return Ok(());
    }
    let patches = patches
        .as_array_mut()
        .ok_or_else(|| Failure::internal("Invalid child owner patches"))?;
    let mut owned = Vec::new();
    for patch in patches.iter().filter(|patch| patch["row"].is_null()) {
        let key = patch["key"]
            .as_str()
            .ok_or_else(|| Failure::internal("Invalid child owner key"))?;
        for binding in crate::template::child_occurrences(&program.child_bindings)
            .filter(|binding| patch["table"] == binding.table)
        {
            if let Some(state) = &binding.state {
                if state.per_user {
                    for state_key in child_viewers::owned(tx, name, scope, &state.relation, key)? {
                        owned.push(json!({"table":state.relation,"key":state_key,"row":null}));
                    }
                } else if row_storage::seek(tx, name, scope, &state.relation, key)?.is_some() {
                    owned.push(json!({"table":state.relation,"key":key,"row":null}));
                }
            }
        }
    }
    patches.extend(owned);
    Ok(())
}

fn bind_child_args<'a>(
    tx: &Transaction<'_>,
    program: &Program,
    name: &str,
    scope: &str,
    actor: &Session,
    event: &'a crate::Event,
) -> Result<Cow<'a, Map<String, Value>>> {
    let args = event
        .args
        .as_object()
        .ok_or_else(|| Failure::new(400, "Event arguments must be an object"))?;
    let Some(binding) = program.child_bindings.get(&event.action) else {
        return Ok(Cow::Borrowed(args));
    };
    let refused = || Failure::new(403, "Child owner binding refused");
    if binding.reference.is_some()
        && (program.private_space || program.observation.is_some() || has_cfc_metadata(tx)?)
    {
        return Err(refused());
    }
    let target = args
        .get("$child")
        .and_then(Value::as_object)
        .ok_or_else(refused)?;
    let key = target
        .get("key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty() && key.len() <= 512)
        .ok_or_else(refused)?;
    if actor.role != Role::Writer
        || target.len() != 3
        || target.get("site").and_then(Value::as_str) != Some(binding.site.as_str())
        || args.contains_key(&binding.owner)
    {
        return Err(refused());
    }
    let token: Id = target
        .get("token")
        .and_then(Value::as_str)
        .and_then(|token| token.parse().ok())
        .ok_or_else(refused)?;
    let secret = stored_space_secret(tx, name, scope)?.ok_or_else(refused)?;
    let verifies = |placement| {
        SpaceIdentity::new(&secret).verifies(
            &Cause::Derived {
                site: SiteId(binding.site_id),
                from: Derivation::Group(IdentityKey::String(&child_cause_key(
                    actor, key, placement,
                ))),
            },
            &token,
        )
    };
    if binding.parent.is_none() && !verifies(None) {
        return Err(refused());
    }
    let row = row_storage::seek(tx, name, scope, &binding.table, key)?.ok_or_else(refused)?;
    let permitted = (binding.state.as_ref().is_some_and(|state| state.per_user)
        || row
            .get("issuer")
            .is_some_and(|issuer| issuer == actor.id.as_str()))
        && binding
            .filter
            .iter()
            .all(|(field, value)| row.get(field) == Some(value));
    if !permitted {
        return Err(refused());
    }
    let placement = if let Some(parent) = &binding.parent {
        let (parent_key, placement) = child_placement(parent, &row).ok_or_else(refused)?;
        let parent_row = row_storage::seek(tx, name, scope, &parent.table, parent_key)?;
        if !parent_row.is_some_and(|row| {
            parent
                .filter
                .iter()
                .all(|(field, value)| row.get(field) == Some(value))
        }) {
            return Err(refused());
        }
        Some((parent_key, placement))
    } else {
        None
    };
    if placement.is_some() && !verifies(placement) {
        return Err(refused());
    }
    let mut bound = args.clone();
    bound.remove("$child");
    bound.insert(binding.owner.clone(), Value::String(key.to_owned()));
    Ok(Cow::Owned(bound))
}

fn apply_event(
    tx: &Transaction<'_>,
    program: &Program,
    scope: &str,
    actor: &Session,
    admission: &Admission,
    CommitResources {
        log,
        writer,
        fixture,
        rules,
        input,
    }: CommitResources<'_>,
) -> Result<Turn> {
    let raw = &admission.event;
    let transfer = program.session_transfers.contains_key(&raw.action);
    if let Some(plan) = &program.session_plan {
        if program.session_inputs.is_empty()
            || !transfer && plan.source["events"].get(&raw.action).is_some()
        {
            return Err(Failure::new(400, "The action runs in the current tab"));
        }
        upgrade::session_state::require_plain_scope(tx, scope)?;
    }
    if transfer
        && (input.is_some()
            || admission.incoming.is_some()
            || admission.fence.is_some()
            || admission.attachments.is_some()
            || !raw.args.as_object().is_some_and(|args| {
                args.len() == 1
                    && args
                        .get("$session")
                        .and_then(Value::as_str)
                        .is_some_and(|text| text.len() <= 4096)
            }))
    {
        return Err(Failure::new(
            400,
            "Supply the tab draft as explicit event input",
        ));
    }
    let attachments = admission.attachments.as_ref();
    let composition = chat_files::admit(tx, program, &raw.action, attachments.is_some())?;
    if composition.is_some() && !program.legacy_attachment_authority && !rules.is_empty() {
        return Err(Failure::new(
            422,
            "Attachment composition requires a local workload",
        ));
    }
    let canonical = composition.map(|(_, composer)| crate::Event {
        action: composer.verb.clone(),
        ..raw.clone()
    });
    let event = canonical.as_ref().unwrap_or(raw);
    let name = event.workload.as_str();
    if program.compiled.event_uses_iteration(&event.action)
        && (program.observation.is_some() || has_cfc_metadata(tx)?)
    {
        return Err(Failure::new(
            422,
            "Handler iteration requires a public unlabeled space",
        ));
    }
    if let Some(observation) = &program.observation {
        observation.admit(tx, event, actor)?;
    }
    if program.embedding.is_some() && (!rules.is_empty() || has_cfc_metadata(tx)?) {
        return Err(Failure::new(422, "Embedding requires a public source"));
    }
    use crate::{effects::tools, sequencer::HostInput};
    let undo = match input {
        Some(HostInput::Undo(request)) => Some(request),
        _ => None,
    };
    let undo_target = boolean_undo::Target {
        workload: name,
        scope,
        program,
    };
    let action = if undo.is_some() {
        program
            .boolean_undo
            .as_ref()
            .map_or("", |binding| binding.verb.as_str())
    } else {
        event.action.as_str()
    };
    let tool = match input {
        Some(HostInput::ConfirmTool(id)) => Some(id.as_str()),
        _ => None,
    };
    let tool_args = if let Some(id) = tool {
        let binding = fixture
            .filter(|_| rules.is_empty() && scope.is_empty())
            .and_then(|fixture| fixture.tool.as_ref())
            .ok_or_else(|| Failure::new(404, "Tool proposal unavailable"))?;
        let args = tools::args(tx, program, &actor.id, id, binding)?;
        if let Some((status, response)) = tools::receipt(tx, id)? {
            return Ok(Turn {
                reply: serde_json::from_str(&response)?,
                status,
                change: None,
            });
        }
        Some(args)
    } else {
        None
    };
    if undo.is_some()
        && (event.instance.is_some()
            || !scope.is_empty()
            || admission.incoming.is_some()
            || admission.fence.is_some()
            || admission.attachments.is_some()
            || !rules.is_empty()
            || !boolean_undo::allowed(tx, program, name)?)
    {
        return Err(Failure::new(
            403,
            "Undo requires a declared local public boolean write",
        ));
    }
    let mut revision = open_space(tx, name, scope, program)?;
    let request = if let Some(undo) = undo {
        json!([undo.original_event_id])
    } else {
        match attachments {
            Some(bundle) => json!([event.action, event.args, bundle.fingerprint()]),
            None => json!([event.action, event.args]),
        }
    }
    .to_string();
    let request = if transfer {
        hash(request.as_bytes())
    } else {
        request
    };
    let receipt_sql = "SELECT request,status,response FROM receipts
                        WHERE workload=? AND scope=? AND actor=? AND action=? AND event_id=?";
    let prior: Option<(String, u16, String)> = if undo.is_some() {
        undo_target.receipt(tx, &actor.id, &event.id.to_string())?
    } else if tool.is_some() {
        None
    } else {
        tx.query_row(
            receipt_sql,
            params![name, scope, actor.id, event.action, event.id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
    };
    if let Some((saved, status, reply)) = prior {
        if request != saved {
            return Err(Failure::new(
                409,
                "Event ID was already used with different input",
            ));
        }
        if let Some(fence) = &admission.fence {
            peer_generation::verify_replay(tx, fence, event, &actor.id)?;
        }
        return Ok(Turn {
            reply: serde_json::from_str(&reply)?,
            status,
            change: None,
        });
    }
    if undo.is_some() && program.boolean_undo.is_none() {
        return Err(Failure::new(403, "This version has no verified inverse"));
    }
    if let Some(bundle) = attachments {
        bundle.check_room(tx, name, scope)?;
    }
    let civil_clock = if program.civil_calendar {
        let (current_revision, clock) =
            civil_calendar::observe(tx, name, scope, view_clock::host_millis()?, revision)?;
        revision = current_revision;
        Some(clock)
    } else {
        None
    };
    let undo_outcome = undo
        .map(|request| undo_target.prepare(tx, &actor.id, request))
        .transpose()?;
    let restored = matches!(undo_outcome, Some(boolean_undo::Outcome::Restore(_)));
    let skipped = matches!(undo_outcome, Some(boolean_undo::Outcome::Changed));
    let args = match (undo_outcome, tool_args) {
        (Some(boolean_undo::Outcome::Restore(args)), _) | (_, Some(args)) => Cow::Owned(args),
        _ => bind_child_args(tx, program, name, scope, actor, event)?,
    };
    let room_target = program.room_directory.as_ref().and_then(|directory| {
        directory
            .target(program, action, &args)
            .map(|key| (directory, key))
    });
    let room_admission = match room_target {
        Some((directory, key)) => directory.admission(tx, program, actor, key)?,
        None => None,
    };
    let ingress = writer.take();
    #[cfg(test)]
    crash_tests::point("assigned");
    let mint = space_identity(tx, name, scope)?;
    let allocation = allocation_id(&mint, name, action, ingress)?;
    log.image.get_mut().at(name, scope, revision);
    let has_topic_activity =
        name == "topics" && scope.is_empty() && topics_activity::supported(program);
    let protected_archive = program
        .item_archive
        .as_ref()
        .filter(|archive| archive.protects_records())
        .zip(program.public_record.as_ref())
        .filter(|_| scope.is_empty());
    let watched_relation = protected_archive.map(|(_, lookup)| lookup.relation());
    let topic_edit = protected_archive.is_none()
        && name == "topics"
        && scope.is_empty()
        && topics_activity::is_edit(program, &event.action);
    let archived_edit = topic_edit
        && args
            .get("topicId")
            .and_then(Value::as_str)
            .map(|key| item_archive::contains(tx, name, key))
            .transpose()?
            .unwrap_or(false);
    let time = if program.compiled.event_uses_admission_time(action)
        || has_topic_activity && (event.action == "file" || topic_edit)
    {
        Some(writer.admission_time(
            &json!([name, scope, actor.id, event.action, event.id]).to_string(),
            &hash(request.as_bytes()),
            name,
            civil_clock.as_ref(),
        )?)
    } else {
        None
    };
    let random_seed = if program.compiled.event_uses_random_seed(action) {
        let seed = writer.admission_random_seed(
            &json!([name, scope, actor.id, event.action, event.id]).to_string(),
            &hash(request.as_bytes()),
        )?;
        #[cfg(test)]
        crash_tests::point("admitted-random-seed");
        Some(seed)
    } else {
        None
    };
    let blocked_link = program.web_link_input.as_ref().map_or_else(
        || {
            name == "topics"
                && event.action == "addLink"
                && topics_links::supported(program)
                && !topics_links::valid_input(&args)
        },
        |binding| binding.blocks(action, &args),
    );
    let attempted = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let (output, request_site) = if skipped {
        (json!({"ok":true,"patches":[]}), None)
    } else if undo.is_some() && !restored {
        (
            json!({"ok":false,"error":{"code":"undo_unavailable","message":"Undo input is unavailable"}}),
            None,
        )
    } else if archived_edit || blocked_link {
        (
            json!({"ok":false,"error":{"code":"refused","message":"Event precondition failed"}}),
            None,
        )
    } else {
        program.compiled.event_on_traced(
            &event_source::EventSource {
                tx,
                mint: &mint,
                ingress,
                program,
                workload: name,
                scope,
                write_trace: watched_relation.map(|relation| (relation, &attempted)),
                layouts: &program.layouts,
                image: &log.image,
                admitted_room: room_target
                    .zip(room_admission.as_deref())
                    .map(|((directory, key), title)| (directory.relation.as_str(), key, title)),
            },
            &actor.id,
            actor.role.wire(),
            action,
            &args,
            commonfabric_core_engine::EventStamp {
                allocation: &allocation,
                time,
                random_seed,
            },
        )
    };
    let mut effect_id = None;
    let mut output = output;
    let direct_request_site = request_site.filter(|_| {
        input.is_none()
            && admission.incoming.is_none()
            && admission.fence.is_none()
            && scope.is_empty()
            && !program.private_space
            && !topic_edit
            && !program.child_bindings.contains_key(&event.action)
    });
    if request_site.is_some()
        && output["error"]["message"] != "Event precondition failed"
        && (direct_request_site.is_none()
            || canonical.is_some()
            || program.observation.is_some()
            || has_cfc_metadata(tx)?)
    {
        output["error"]["message"] = json!("Event precondition failed");
    }
    for key in attempted.into_inner() {
        if output["ok"] != true {
            break;
        }
        if item_archive::contains(tx, name, &key)? {
            output = json!({"ok":false,"error":{"code":"refused","message":"Event precondition failed"}});
            break;
        }
    }
    if output["ok"] == true
        && scope.is_empty()
        && let Some(window) = &program.public_edited_window
        && let Err(error) = window.validate(tx, name, &output["patches"])
    {
        if error.status.as_u16() != 422 {
            return Err(error);
        }
        output =
            json!({"ok":false,"error":{"code":"refused","message":"Event precondition failed"}});
    }
    if let Some(intent) = output
        .as_object_mut()
        .and_then(|reply| reply.remove("scheduledEffect"))
    {
        let scheduled = serde_json::from_value(intent)?;
        if let Some(fixture) = fixture.filter(|_| scope.is_empty() && !program.private_space) {
            effect_id = Some(effects::stage_scheduled(
                tx,
                fixture,
                effects::ScheduledContext {
                    program,
                    event,
                    actor,
                    ingress,
                },
                scheduled,
            )?);
            #[cfg(test)]
            crash_tests::point("effect_staged");
        } else {
            output = json!({"ok":false,"error":{"code":"refused","message":"Scheduled effect unavailable"}});
        }
    }
    let dialog = if output["ok"] == true
        && scope.is_empty()
        && !program.private_space
        && admission.incoming.is_none()
        && admission.fence.is_none()
        && tool.is_none()
        && undo.is_none()
    {
        dialog::admit(tx, program, event, &actor.id, ingress, effect_id.as_deref())?
    } else {
        None
    };
    let (mut reply, status, changed) = if output["ok"] == true {
        retire_children(tx, name, scope, program, &mut output["patches"])?;
        nearest::apply(tx, name, scope, program, &output["patches"])?;
        if program.embedding.is_some() {
            embedding::remove_deleted(tx, name, &output["patches"])?;
        }
        undo_target.record(
            tx,
            ingress,
            &output["patches"],
            input.is_none()
                && admission.incoming.is_none()
                && admission.fence.is_none()
                && rules.is_empty()
                && program
                    .boolean_undo
                    .as_ref()
                    .is_some_and(|binding| binding.verb == action),
        )?;
        let files = composition
            .zip(attachments)
            .map(|((projection, composer), bundle)| {
                let target = chat_files::FileTarget {
                    workload: name,
                    scope,
                    relation: projection.relation(),
                };
                let key =
                    bundle.target_row(tx, &target, composer, program, actor, &output["patches"])?;
                Ok::<_, Failure>((target, bundle, key.to_owned()))
            })
            .transpose()?;
        let changed = apply(tx, name, scope, &output["patches"], Some(log))?;
        if changed
            && scope.is_empty()
            && let Some(window) = &program.activity_window
        {
            window.apply(tx, name, &output["patches"])?;
        }
        if changed {
            kept_rows::apply(tx, program, name, scope, &output["patches"])?;
        }
        let changed = changed || (program.embedding.is_some() && effect_id.is_some());
        if let Some((target, bundle, key)) = files {
            bundle.insert(tx, &target, &key)?;
        }
        if civil_clock.is_some() {
            period_carry::mark_superseded(tx, name, scope, &output["patches"])?;
        }
        if scope.is_empty() && program.public_search.is_some() {
            public_search::apply(tx, name, program, &output["patches"])?;
        }
        if name == "topics" && scope.is_empty() && topics_search::supported(program) {
            if topics_search::retains_legacy_mentions(program) {
                topics_search::apply(tx, &output["patches"])?;
            }
            if has_topic_activity {
                topics_activity::apply(tx, &output["patches"], time, topic_edit)?;
            }
        }

        #[cfg(test)]
        crash_tests::point("patched");
        if changed {
            revision += 1;
            if scope.is_empty()
                && let Some(window) = &program.public_item_window
            {
                window.advance(tx, name, &output["patches"], revision)?;
            }
            if scope.is_empty()
                && let Some(window) = &program.public_edited_window
            {
                window.advance(tx, name, &output["patches"], revision)?;
            }
            if scope.is_empty()
                && let Some(binding) = &program.public_prose_references
            {
                binding.advance(tx, name, &output["patches"], revision)?;
            }
            kept_rows::advance(tx, program, name, scope, &actor.id, &output["patches"])?;
            child_viewers::advance(tx, program, name, scope, actor, &event.action)?;
            actor_positions::advance(tx, program, name, scope, &actor.id, &output["patches"])?;
            view_positions::advance(tx, program, name, scope, revision, &output["patches"])?;
            log.image.get_mut().revision = revision;
            tx.execute(
                "UPDATE spaces SET revision=? WHERE workload=? AND scope=?",
                params![revision, name, scope],
            )?;
        }
        (json!({"ok":true,"revision":revision}), 200, changed)
    } else {
        if matches!(
            output["error"]["code"].as_str(),
            Some("invalid_snapshot" | "invalid_plan" | "store_read_failed")
        ) {
            require_success(&output)?;
        }
        (
            json!({"ok":false,"error":output["error"],"revision":revision}),
            422,
            false,
        )
    };
    if undo.is_some() && status == 200 {
        reply["undo"] = json!(if skipped { "skipped" } else { "restored" });
    }
    if changed && scope.is_empty() && !rules.is_empty() && public_rules::is_public(program) {
        public_rules::stage(
            tx,
            rules,
            event,
            actor,
            ingress,
            admission.incoming.as_ref().map_or(0, |event| event.hops),
        )?;
    }
    reply["revision"] = json!(actor_positions::revision(
        tx, program, name, scope, &actor.id, revision
    )?);
    if program.compiled.direct_nearest().is_some() {
        reply["revision"] = json!(nearest::visible_revision(
            tx, name, scope, program, &actor.id, revision
        )?);
    }
    if child_viewers::enabled(program) {
        reply["revision"] = json!(child_viewers::revision(
            tx, program, name, scope, actor, revision
        )?);
    }
    if let Some(map) = program.compiled.kept_flat_map() {
        reply["revision"] = json!(kept_rows::revision(tx, &map, name, scope, &actor.id)?);
    }
    if let Some(effect_id) = effect_id {
        reply["effectId"] = json!(effect_id);
    }
    if let Some(id) = tool {
        tx.execute(
            "INSERT INTO crr_local_tool_receipts(id,response,status,ingress) VALUES (?,?,?,?)",
            params![id, reply.to_string(), status, ingress.to_be_bytes()],
        )?;
    } else if undo.is_some() {
        tx.execute(
            "INSERT INTO crr_boolean_undo_receipts(workload,scope,actor,event_id,request,status,response,ingress) VALUES (?,?,?,?,?,?,?,?)",
            params![name,scope,actor.id,event.id.to_string(),request,status,reply.to_string(),ingress.to_be_bytes()],
        )?;
    } else {
        tx.execute(
        "INSERT INTO receipts(workload,scope,actor,action,event_id,request,status,response,ingress) VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            name,
            scope,
            actor.id,
            event.action,
            event.id.to_string(),
            request,
            status,
            reply.to_string(),ingress.to_be_bytes()
        ],
    )?;
    }
    if let Some(index) = direct_request_site {
        source_debug::record(tx, program, event, &actor.id, index)?;
    }
    if let Some(fence) = &admission.fence {
        peer_generation::record(tx, fence, event, &actor.id)?;
    }
    #[cfg(test)]
    crash_tests::point("receipt");
    log.admit(name, scope, program, ingress)?;
    Ok(Turn {
        reply,
        status,
        change: dialog.or_else(|| {
            changed.then(|| Change {
                workload: name.to_owned(),
                scope: scope.to_owned(),
            })
        }),
    })
}

// Fixture IR has one event allocation site per verb. Compiled multi-site
// handlers supply their lock's site ID and their own per-site ordinal.
fn stored_space_secret(tx: &Transaction<'_>, name: &str, scope: &str) -> Result<Option<[u8; 32]>> {
    Ok(tx
        .query_row(
            "SELECT secret FROM space_mints WHERE workload=? AND scope=?",
            params![name, scope],
            |r| r.get(0),
        )
        .optional()?)
}

fn space_identity(tx: &Transaction<'_>, name: &str, scope: &str) -> Result<SpaceIdentity> {
    let secret = if let Some(secret) = stored_space_secret(tx, name, scope)? {
        secret
    } else {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(Failure::internal)?;
        tx.execute(
            "INSERT INTO space_mints VALUES (?,?,?)",
            params![name, scope, secret],
        )?;
        secret
    };
    Ok(SpaceIdentity::new(&secret))
}

fn allocation_id(mint: &SpaceIdentity, name: &str, action: &str, ingress: u64) -> Result<String> {
    let site = SiteId(
        Sha256::digest(serde_json::to_vec(&(
            "cf-fixture-event-site/v1",
            name,
            action,
        ))?)
        .into(),
    );
    Ok(mint
        .mint(&Cause::Created {
            ingress,
            site,
            ordinal: 0,
        })
        .to_string())
}

fn require_success(output: &Value) -> Result<()> {
    if output["ok"] != true {
        eprintln!(
            "Core rejected a trusted plan or stored state: {}",
            output["error"]
        );
        return Err(Failure::new(500, "The engine could not open the workload"));
    }
    Ok(())
}

fn open_space(tx: &Transaction<'_>, name: &str, scope: &str, program: &Program) -> Result<i64> {
    let existing: Option<(String, i64)> = tx
        .query_row(
            "SELECT plan_hash,revision FROM spaces WHERE workload=? AND scope=?",
            params![name, scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((digest, revision)) = existing {
        if digest != program.digest {
            return Err(Failure::new(
                409,
                "Stored rows belong to a different plan version",
            ));
        }
        return Ok(revision);
    }
    let time = program
        .compiled
        .view_inputs()
        .time_bucket
        .then(view_clock::host_millis)
        .transpose()?;
    let time = if let Some(time) = time.filter(|_| program.civil_calendar) {
        Some(civil_calendar::Clock::load(tx, name)?.date_at(time)?)
    } else {
        time
    };
    let result = program.compiled.evaluate(
        json!({"op":"initialize","snapshot":{},"actor":{"id":"fixture-owner","role":"owner"},"time":time}),
    );
    require_success(&result)?;
    tx.execute(
        "INSERT INTO spaces(workload,scope,plan_hash,revision) VALUES (?,?,?,0)",
        params![name, scope, program.digest],
    )?;
    nearest::apply(tx, name, scope, program, &result["patches"])?;
    apply(tx, name, scope, &result["patches"], None)?;
    if scope.is_empty()
        && let Some(window) = &program.activity_window
    {
        window.apply(tx, name, &result["patches"])?;
    }
    kept_rows::apply(tx, program, name, scope, &result["patches"])?;
    if scope.is_empty()
        && let Some(window) = &program.public_item_window
    {
        window.advance(tx, name, &result["patches"], 0)?;
    }
    if scope.is_empty()
        && let Some(window) = &program.public_edited_window
    {
        window.advance(tx, name, &result["patches"], 0)?;
    }
    if scope.is_empty()
        && let Some(binding) = &program.public_prose_references
    {
        binding.advance(tx, name, &result["patches"], 0)?;
    }
    if scope.is_empty() && program.public_search.is_some() {
        public_search::apply(tx, name, program, &result["patches"])?;
    }
    if name == "topics" && scope.is_empty() && topics_search::supported(program) {
        topics_search::apply(tx, &result["patches"])?;
    }

    Ok(0)
}

fn snapshot(tx: &Transaction<'_>, name: &str, scope: &str) -> Result<Value> {
    let mut tables = BTreeMap::<String, Map<String, Value>>::new();
    row_storage::visit(tx, name, scope, None, |relation, key, stored| {
        tables
            .entry(relation.into())
            .or_default()
            .insert(key.into(), Value::Object(stored.decode()?));
        Ok(true)
    })?;
    Ok(serde_json::to_value(tables)?)
}

fn apply(
    tx: &Transaction<'_>,
    name: &str,
    scope: &str,
    patches: &Value,
    mut log: Option<&mut BatchLog>,
) -> Result<bool> {
    let malformed = || Failure::new(500, "Invalid patch from the engine");
    let items = patches.as_array().ok_or_else(malformed)?;
    for patch in items {
        let relation = patch["table"].as_str().ok_or_else(malformed)?;
        let key = patch["key"].as_str().ok_or_else(malformed)?;
        if let Some(log) = log.as_deref_mut() {
            log.remember(tx, name, scope, relation, key)?;
            log.image
                .get_mut()
                .write(relation, key, patch["row"].as_object());
        }
        let body = match patch.get("row") {
            Some(Value::Null) => None,
            Some(Value::Object(body)) => Some(body),
            _ => return Err(malformed()),
        };
        row_storage::write(tx, name, scope, relation, key, body)?;
    }
    Ok(!items.is_empty())
}

#[test]
fn compiled_workload_digests_match_their_release() {
    for (source, digest, private) in [
        (crate::FABRICHAT_PLAN, upgrade::FABRICHAT_V20, false),
        (crate::HOME_PLAN, upgrade::HOME_V5, true),
        (crate::TOPICS_PLAN, topics_activity::TOPICS_V7, false),
        (crate::LUNCH_POLL_PLAN, upgrade::LUNCH_V8, false),
    ] {
        let plan = serde_json::from_str(source).unwrap();
        let program = Program::load(plan, private, false).unwrap();
        assert_eq!(program.digest, digest);
    }
}
