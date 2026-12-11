//! Partition attachments tied to a verified authored row.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{Change, Program, Store, instance_scope, open_space};
use crate::{Failure, InstanceId, Result, session_role::Session};

pub(crate) const MAX_BYTES: usize = 2 * 1024 * 1024;
const ROOM_BYTES: i64 = 32 * 1024 * 1024;
const ROOM_FILES: i64 = 256;

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_attachment_files(
           workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL,
           id TEXT NOT NULL, message_id TEXT NOT NULL, name TEXT NOT NULL,
           media_type TEXT NOT NULL, body BLOB NOT NULL,
           size INTEGER NOT NULL CHECK(size=length(body) AND size>0 AND size<=2097152),
           PRIMARY KEY(workload,scope,id),
           FOREIGN KEY(workload,scope,relation,message_id)
             REFERENCES rows(workload,scope,relation,row_key) ON DELETE CASCADE
         ) STRICT;
         CREATE TABLE IF NOT EXISTS crr_attachment_views(
           workload TEXT NOT NULL, plan_digest TEXT NOT NULL, descriptor TEXT NOT NULL,
           PRIMARY KEY(workload,plan_digest)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Projection {
    relation: String,
    source: String,
    output: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    compose: BTreeMap<String, Composer>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Composer {
    pub(super) verb: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    marker: Option<Marker>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Marker {
    relation: String,
    source_field: String,
    marker_field: String,
}

fn invalid_composer() -> Failure {
    Failure::new(409, "Invalid checked attachment composer")
}

impl super::Program {
    pub(crate) fn file_controls(&self) -> Option<Value> {
        let binding = self.attachment_view.as_deref()?;
        let upload = self.plan["view"][&binding.source]["project"]
            .as_array()
            .is_none_or(|fields| fields.iter().any(|field| field == "issuer"));
        Some(json!({"source":binding.source,"output":binding.output,"upload":upload}))
    }

    pub(crate) fn bridge_retained_file_controls(&self, template: &mut Value) {
        if self.legacy_attachment_authority
            && self.attachment_view.is_some()
            && self
                .field_lock
                .as_ref()
                .and_then(|lock| lock["revision"].as_u64())
                .is_some_and(|revision| revision <= 10)
            && template[0]["presentation"] == "fabrichat"
        {
            bridge_retained_template(template, None);
        }
    }

    pub(crate) fn is_attachment_composer(&self, verb: &str) -> bool {
        self.attachment_view
            .as_ref()
            .is_some_and(|view| view.compose.contains_key(verb))
    }
}

impl Projection {
    pub(super) fn relation(&self) -> &str {
        &self.relation
    }

    pub(super) fn can_adopt_composer(&self, next: &Self) -> bool {
        self.compose.is_empty()
            && !next.compose.is_empty()
            && self.relation == next.relation
            && self.source == next.source
            && self.output == next.output
    }

    pub(super) fn keeps_composers(&self, next: &Self) -> bool {
        self.compose
            .iter()
            .all(|(alias, composer)| next.compose.get(alias) == Some(composer))
    }

    pub(super) fn has_same_relation(&self, other: &Self) -> bool {
        self.relation == other.relation
    }

    pub(super) fn verify(&self, program: &Program) -> Result<()> {
        let simple = |name: &str| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        };
        let view = &program.plan["view"];
        let source = &view[&self.source];
        let relation = &program.plan["tables"][&self.relation];
        if program.private_space
            || !simple(&self.output)
            || view.get(&self.output).is_some()
            || !program.layouts.contains_key(&self.relation)
            || source["$"] != "rows"
            || source["table"] != self.relation
            || source["project"]
                .as_array()
                .is_none_or(|fields| !fields.iter().any(|field| field == "$key"))
            || relation["read"] != "all"
            || relation["write"] != "issuer"
            || relation["fields"]["issuer"] != "string"
        {
            return Err(Failure::new(
                409,
                "An attachment projection needs a checked public issuer collection and projected row keys",
            ));
        }
        let mut verbs = BTreeSet::new();
        if self.compose.len() > 8
            || !self.compose.is_empty()
                && (self.output == "composeFiles" || view.get("composeFiles").is_some())
        {
            return Err(invalid_composer());
        }
        for (alias, composer) in &self.compose {
            if !verbs.insert(&composer.verb) || self.compose.contains_key(&composer.verb) {
                return Err(invalid_composer());
            }
            composer.verify(program, &self.relation, alias)?;
        }
        Ok(())
    }
}

// Map the shipped presentation's attachment placeholders to shared bindings
// without changing its stored descriptor or executable identity.
fn bridge_retained_template(node: &mut Value, key: Option<&Value>) {
    if let Some(nodes) = node.as_array_mut() {
        for node in nodes {
            bridge_retained_template(node, key);
        }
    } else if let Some(parts) = node.as_object_mut() {
        let div = parts.get("tag").is_some_and(|tag| tag == "div");
        let details = parts.get("tag").is_some_and(|tag| tag == "details");
        let mut bound = None;
        if let Some(attrs) = parts.get_mut("attrs").and_then(Value::as_object_mut) {
            bound = attrs.get("data-message").cloned();
            if details && attrs.contains_key("data-chat-file-directory") {
                attrs.insert("data-row-file-directory".into(), json!(""));
            }
            if div {
                if attrs.contains_key("data-chat-file-list") {
                    attrs.insert("data-row-file-list".into(), json!(""));
                }
                if attrs.get("class") == Some(&json!("chat-files"))
                    && let Some(key) = key
                    && !attrs.contains_key("data-row-files")
                {
                    attrs.insert("data-row-files".into(), key.clone());
                    attrs.insert("data-row-file-upload".into(), json!({"slot":"editing"}));
                }
            }
        }
        for part in parts.values_mut() {
            bridge_retained_template(part, bound.as_ref().or(key));
        }
    }
}

/// Recognize an actor-owned compare-and-clear around an existing admitted write.
pub(super) fn without_owned_draft(
    program: &Program,
    steps: &[Value],
) -> Option<(String, Vec<Value>)> {
    let clear = steps.last()?;
    let writes = clear["then"].as_array()?;
    let [write] = writes.as_slice() else {
        return None;
    };
    let table = write["table"].as_str()?;
    let fields = write["fields"].as_object()?;
    let revision = fields.iter().find(|(_, value)| value["$"] == "arg")?;
    let text = fields
        .iter()
        .find(|(_, value)| value.as_str() == Some(""))?;
    let revision_arg = revision.1["name"].as_str()?;
    if program.plan["tables"][table]
        != json!({
            "read":"self", "write":"self",
            "fields":{(revision.0):"string", (text.0):"string"}
        })
    {
        return None;
    }
    let key = json!({"$":"actor"});
    let captures = [
        json!({"op":"capture","value":{"$":"exists","table":table,"key":key}}),
        json!({"op":"capture","value":{"$":"get","table":table,"key":key,"field":revision.0}}),
        json!({"op":"capture","value":{"$":"get","table":table,"key":key,"field":text.0}}),
    ];
    let first = steps.windows(3).position(|window| window == captures)?;
    let text_arg = clear["test"]["then"]["right"]["name"].as_str()?;
    let expected = json!({
        "op":"if","test":{"$":"if","test":{"$":"if",
            "test":{"$":"local","slot":0},
            "then":{"$":"eq","left":{"$":"local","slot":1},
                "right":{"$":"arg","name":revision_arg}},
            "else":false},
            "then":{"$":"eq","left":{"$":"local","slot":2},
                "right":{"$":"arg","name":text_arg}},
            "else":false},
        "then":[{"op":"put","table":table,"key":key,
            "fields":{(revision.0):{"$":"arg","name":revision_arg},(text.0):""}}],
        "else":[]
    });
    if *clear != expected {
        return None;
    }
    let remaining: Vec<_> = steps[..first]
        .iter()
        .chain(&steps[first + 3..steps.len() - 1])
        .cloned()
        .collect();
    if !remaining.iter().any(|step| {
        step["op"] == "put"
            && step["table"] != table
            && step["fields"].as_object().is_some_and(|fields| {
                fields
                    .values()
                    .any(|value| *value == json!({"$":"arg","name":text_arg}))
            })
    }) || remaining.iter().any(|step| step["op"] == "capture")
    {
        return None;
    }
    Some((table.to_owned(), remaining))
}

impl Composer {
    fn verify(&self, program: &Program, relation: &str, alias: &str) -> Result<()> {
        let events = &program.plan["events"];
        let Some(steps) = events[&self.verb].as_array() else {
            return Err(invalid_composer());
        };
        let public = &program.display["verbs"][alias]["args"];
        if program.observation.is_some()
            || program.embedding.is_some()
            || !events[alias].is_array()
            || !public.is_object()
            || public != &program.display["verbs"][&self.verb]["args"]
            || program.child_bindings.contains_key(alias)
            || program.child_bindings.contains_key(&self.verb)
            || program
                .dialogs
                .values()
                .any(|binding| binding.clear == self.verb || binding.clear == alias)
        {
            return Err(invalid_composer());
        }
        let key = json!({"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]});
        let reviewed = without_owned_draft(program, steps);
        let steps = reviewed.as_ref().map_or(steps, |(_, steps)| steps);
        let mut primary: Option<&Value> = None;
        let mut marker: Option<&Value> = None;
        for step in steps {
            if step["op"] == "require" {
                continue;
            }
            if step["op"] != "put" || step["key"] != key {
                return Err(invalid_composer());
            }
            if step["table"] == relation && step.get("when").is_none() && primary.is_none() {
                primary = Some(step);
            } else if self
                .marker
                .as_ref()
                .is_some_and(|spec| step["table"] == spec.relation)
                && step["table"] != relation
                && marker.is_none()
            {
                marker = Some(step);
            } else {
                return Err(invalid_composer());
            }
        }
        let primary = primary.ok_or_else(invalid_composer)?;
        match (&self.marker, marker) {
            (None, None) => {}
            (Some(spec), Some(marker)) => {
                let schema = &program.plan["tables"][&spec.relation];
                let source = &program.plan["tables"][relation];
                if schema["read"] != "all"
                    || schema["write"] != "issuer"
                    || schema["fields"][&spec.marker_field] != "string"
                    || source["fields"][&spec.source_field] != "string"
                    || marker["fields"][&spec.marker_field].is_null()
                    || marker["fields"][&spec.marker_field] != primary["fields"][&spec.source_field]
                {
                    return Err(invalid_composer());
                }
            }
            _ => return Err(invalid_composer()),
        }
        Ok(())
    }
}

pub(super) fn bind(db: &Connection, workload: &str, program: &Program) -> Result<()> {
    if program.layouts.is_empty() {
        return Ok(());
    }
    let owner_relation = program.attachment_view.as_deref().map(Projection::relation);
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM row_attachment_files WHERE workload=?1
                       AND relation IS NOT ?2)",
        params![workload, owner_relation],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(Failure::new(
            409,
            "Stored attachments require their original owner relation",
        ));
    }
    let held: Option<String> = db
        .query_row(
            "SELECT descriptor FROM crr_attachment_views WHERE workload=?1 AND plan_digest=?2",
            params![workload, program.digest],
            |row| row.get(0),
        )
        .optional()?;
    let next = program.attachment_view.as_deref();
    if let Some(held) = held {
        let frozen: Projection = serde_json::from_str(&held)?;
        if let Some(next) = next
            .filter(|next| program.legacy_attachment_authority && frozen.can_adopt_composer(next))
        {
            db.execute(
                "UPDATE crr_attachment_views SET descriptor=?3 WHERE workload=?1 AND plan_digest=?2",
                params![workload, program.digest, serde_json::to_string(next)?],
            )?;
        } else if Some(&frozen) != next {
            return Err(Failure::new(
                409,
                "The attachment projection differs from the verified plan binding",
            ));
        }
    } else if let Some(next) = next {
        db.execute(
            "INSERT INTO crr_attachment_views VALUES(?1,?2,?3)",
            params![workload, program.digest, serde_json::to_string(next)?],
        )?;
    }
    Ok(())
}

fn projection<'a>(tx: &Transaction<'_>, program: &'a Program) -> Result<Option<&'a Projection>> {
    let Some(projection) = program.attachment_view.as_deref() else {
        return Ok(None);
    };
    if !program.legacy_attachment_authority && super::has_cfc_metadata(tx)? {
        return Ok(None);
    }
    Ok(Some(projection))
}

pub(super) fn composing_supported(tx: &Transaction<'_>, program: &Program) -> Result<bool> {
    Ok(projection(tx, program)?.is_some_and(|target| !target.compose.is_empty()))
}

pub(super) fn admit<'a>(
    tx: &Transaction<'_>,
    program: &'a Program,
    action: &str,
    bundled: bool,
) -> Result<Option<(&'a Projection, &'a Composer)>> {
    let unavailable = || Failure::new(422, "Message attachment bundle unavailable");
    let Some(target) = program.attachment_view.as_deref() else {
        return if bundled {
            Err(unavailable())
        } else {
            Ok(None)
        };
    };
    if bundled {
        let composer = target.compose.get(action).ok_or_else(unavailable)?;
        if projection(tx, program)?.is_none() {
            return Err(unavailable());
        }
        Ok(Some((target, composer)))
    } else if target
        .compose
        .values()
        .any(|composer| composer.verb == action)
    {
        Err(unavailable())
    } else {
        Ok(None)
    }
}

pub(crate) const MAX_COMPOSER_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_COMPOSER_FILES: usize = 8;

pub(crate) struct SelectedFile {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    pub(crate) body: axum::body::Bytes,
}

impl SelectedFile {
    pub(crate) fn validate(&self) -> Result<()> {
        if !valid_file(&self.name, &self.body) {
            return Err(Failure::new(400, "Invalid attachment name or size"));
        }
        Ok(())
    }
}

pub(crate) struct Bundle {
    pub(crate) files: Vec<SelectedFile>,
    pub(crate) _permit: tokio::sync::SemaphorePermit<'static>,
}

impl Bundle {
    pub(super) fn fingerprint(&self) -> Value {
        json!(
            self.files
                .iter()
                .map(|file| {
                    json!([
                        file.id,
                        file.name,
                        format!("{:x}", Sha256::digest(&file.body))
                    ])
                })
                .collect::<Vec<_>>()
        )
    }

    pub(super) fn check_room(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        scope: &str,
    ) -> Result<()> {
        check_capacity(
            tx,
            workload,
            scope,
            self.files.len(),
            self.files.iter().map(|file| file.body.len()).sum(),
        )?;
        let mut present = tx.prepare_cached(
            "SELECT 1 FROM row_attachment_files WHERE workload=?1 AND scope=?2 AND id=?3",
        )?;
        for file in &self.files {
            if present.exists(params![workload, scope, file.id.to_string()])? {
                return Err(Failure::new(409, "Attachment ID is already used"));
            }
        }
        Ok(())
    }

    pub(super) fn target_row<'a>(
        &self,
        tx: &Transaction<'_>,
        target: &FileTarget<'_>,
        composer: &Composer,
        program: &Program,
        actor: &Session,
        patches: &'a Value,
    ) -> Result<&'a str> {
        let invalid = || {
            Failure::new(
                500,
                "Expected one newly authored row for this attachment bundle",
            )
        };
        let emitted = patches.as_array().ok_or_else(invalid)?;
        let mut owner = emitted
            .iter()
            .filter(|patch| patch["table"] == target.relation);
        let row = owner.next().ok_or_else(invalid)?;
        let id = row["key"].as_str().ok_or_else(invalid)?;
        if owner.next().is_some() || row["row"]["issuer"] != actor.id {
            return Err(invalid());
        }
        let draft_relation = program.plan["events"][&composer.verb]
            .as_array()
            .and_then(|steps| without_owned_draft(program, steps))
            .map(|(relation, _)| relation);
        let mut marker_seen = false;
        let mut draft_seen = false;
        for patch in emitted
            .iter()
            .filter(|patch| patch["table"] != target.relation)
        {
            if let Some(spec) = composer
                .marker
                .as_ref()
                .filter(|spec| patch["table"] == spec.relation)
            {
                if marker_seen
                    || patch["key"] != id
                    || patch["row"]["issuer"] != actor.id
                    || patch["row"][&spec.marker_field] != row["row"][&spec.source_field]
                {
                    return Err(invalid());
                }
                marker_seen = true;
            } else if !draft_seen
                && draft_relation
                    .as_ref()
                    .is_some_and(|draft| patch["table"] == *draft)
                && patch["key"] == actor.id
            {
                draft_seen = true;
            } else {
                return Err(invalid());
            }
        }
        if super::row_storage::seek(tx, target.workload, target.scope, target.relation, id)?
            .is_some()
        {
            return Err(invalid());
        }
        Ok(id)
    }

    pub(super) fn insert(
        &self,
        tx: &Transaction<'_>,
        target: &FileTarget<'_>,
        id: &str,
    ) -> Result<()> {
        for file in &self.files {
            target.insert(tx, id, &file.id.to_string(), &file.name, &file.body)?;
        }
        Ok(())
    }
}

fn valid_file(name: &str, body: &[u8]) -> bool {
    !name.trim().is_empty()
        && name.len() <= 240
        && !name
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\'))
        && !body.is_empty()
        && body.len() <= MAX_BYTES
}

fn check_capacity(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    files: usize,
    bytes: usize,
) -> Result<()> {
    let (count, used): (i64, i64) = tx.query_row(
        "SELECT count(*),coalesce(sum(size),0) FROM row_attachment_files WHERE workload=?1 AND scope=?2",
        params![workload, scope],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if count + files as i64 > ROOM_FILES || used + bytes as i64 > ROOM_BYTES {
        return Err(Failure::new(
            413,
            "This room has reached its attachment limit",
        ));
    }
    Ok(())
}

pub(super) struct FileTarget<'a> {
    pub(super) workload: &'a str,
    pub(super) scope: &'a str,
    pub(super) relation: &'a str,
}

impl FileTarget<'_> {
    fn insert(
        &self,
        tx: &Transaction<'_>,
        owner: &str,
        id: &str,
        name: &str,
        body: &[u8],
    ) -> Result<()> {
        tx.execute(
            "INSERT INTO row_attachment_files
               (workload,scope,relation,id,message_id,name,media_type,body,size)
               VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                self.workload,
                self.scope,
                self.relation,
                id,
                owner,
                name,
                media_type(body),
                body,
                body.len() as i64
            ],
        )?;
        super::row_storage::mark_typed(tx, super::row_storage::ATTACHMENTS_SCHEMA_VERSION)
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    id: String,
    message_id: String,
    name: String,
    media_type: String,
    size: i64,
}

fn metadata(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
) -> Result<Vec<Metadata>> {
    let mut select = tx.prepare_cached(
        "SELECT f.id,f.message_id,f.name,f.media_type,f.size FROM row_attachment_files f
         JOIN rows r ON r.workload=f.workload AND r.scope=f.scope
           AND r.relation=f.relation AND r.row_key=f.message_id
         WHERE f.workload=?1 AND f.scope=?2 AND f.relation=?3 ORDER BY f.rowid LIMIT ?4",
    )?;
    Ok(select
        .query_map(params![workload, scope, relation, ROOM_FILES], |row| {
            Ok(Metadata {
                id: row.get(0)?,
                message_id: row.get(1)?,
                name: row.get(2)?,
                media_type: row.get(3)?,
                size: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn project(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    program: &Program,
    view: &mut Value,
) -> Result<()> {
    let Some(projection) = projection(tx, program)? else {
        return Ok(());
    };
    let messages: std::collections::BTreeSet<_> = view[&projection.source]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["$key"].as_str())
        .collect();
    let files = metadata(tx, workload, scope, &projection.relation)?
        .into_iter()
        .filter(|file| messages.contains(file.message_id.as_str()))
        .collect::<Vec<_>>();
    view[&projection.output] = json!(files);
    Ok(())
}

pub(crate) struct Upload {
    pub(crate) id: Uuid,
    pub(crate) message: String,
    pub(crate) name: String,
    pub(crate) body: axum::body::Bytes,
}

pub(crate) struct File {
    pub(crate) name: String,
    pub(crate) media_type: String,
    pub(crate) body: Vec<u8>,
}

// Other content is always downloaded as application/octet-stream.
fn media_type(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else {
        "application/octet-stream"
    }
}

impl Store {
    pub(crate) fn add_attachment(
        &mut self,
        workload: &str,
        actor: &Session,
        instance: Option<InstanceId>,
        upload: Upload,
    ) -> Result<Option<Change>> {
        if actor.role != crate::session_role::Role::Writer {
            return Err(Failure::new(403, "Only writers can attach files"));
        }
        let Upload {
            id,
            message,
            name,
            body,
        } = upload;
        if !valid_file(&name, &body) || message.is_empty() || message.len() > 256 {
            return Err(Failure::new(
                400,
                "Invalid attachment name, message, or size",
            ));
        }
        let program = self.programs.get(workload).ok_or_else(unavailable)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let relation = &projection(&tx, program)?.ok_or_else(unavailable)?.relation;
        let room = instance_scope(&tx, &self.programs, workload, actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let id = id.to_string();
        open_space(&tx, workload, scope, program)?;
        let owner: Option<String> = tx
            .query_row(
                "SELECT json_extract(body,'$.issuer') FROM rows
             WHERE workload=?1 AND scope=?2 AND relation=?3 AND row_key=?4",
                params![workload, scope, relation, message],
                |row| row.get(0),
            )
            .optional()?;
        if owner.as_deref() != Some(actor.id.as_str()) {
            return Err(Failure::new(
                404,
                "Your attachment row was not found in this scope",
            ));
        }
        let duplicate: Option<bool> = tx
            .query_row(
                "SELECT relation=?1 AND message_id=?2 AND name=?3 AND body=?
             FROM row_attachment_files WHERE workload=?5 AND scope=?6 AND id=?7",
                params![relation, message, name, body.as_ref(), workload, scope, id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(duplicate) = duplicate {
            return if duplicate {
                Ok(None)
            } else {
                Err(Failure::new(409, "Attachment ID is already used"))
            };
        }
        check_capacity(&tx, workload, scope, 1, body.len())?;
        let target = FileTarget {
            workload,
            scope,
            relation,
        };
        target.insert(&tx, &message, &id, &name, &body)?;
        tx.execute(
            "UPDATE spaces SET revision=revision+1 WHERE workload=?1 AND scope=?2",
            params![workload, scope],
        )?;
        tx.commit()?;
        Ok(Some(Change {
            workload: workload.into(),
            scope: scope.into(),
        }))
    }

    pub(crate) fn list_attachments(
        &mut self,
        workload: &str,
        actor: &Session,
        instance: Option<InstanceId>,
    ) -> Result<Value> {
        let program = self.programs.get(workload).ok_or_else(unavailable)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let relation = &projection(&tx, program)?.ok_or_else(unavailable)?.relation;
        let room = instance_scope(&tx, &self.programs, workload, actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let files = metadata(&tx, workload, scope, relation)?;
        tx.commit()?;
        Ok(json!({"ok":true,"files":files}))
    }

    pub(crate) fn read_attachment(
        &mut self,
        workload: &str,
        actor: &Session,
        instance: Option<InstanceId>,
        id: Uuid,
    ) -> Result<File> {
        let program = self.programs.get(workload).ok_or_else(unavailable)?;
        let tx = self.db.transaction()?;
        self.writer.check_epoch(&tx)?;
        let relation = &projection(&tx, program)?.ok_or_else(unavailable)?.relation;
        let room = instance_scope(&tx, &self.programs, workload, actor, instance)?;
        let scope = room.as_ref().map_or("", |(scope, _)| scope.as_str());
        let file = tx
            .query_row(
                "SELECT f.name,f.media_type,f.body FROM row_attachment_files f
             JOIN rows r ON r.workload=f.workload AND r.scope=f.scope
               AND r.relation=f.relation AND r.row_key=f.message_id
             WHERE f.workload=?1 AND f.scope=?2 AND f.relation=?3 AND f.id=?4",
                params![workload, scope, relation, id.to_string()],
                |row| {
                    Ok(File {
                        name: row.get(0)?,
                        media_type: row.get(1)?,
                        body: row.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Failure::new(404, "Attachment not found"))?;
        tx.commit()?;
        Ok(file)
    }
}

fn unavailable() -> Failure {
    Failure::new(404, "Attachments are unavailable")
}
