//! Actor-private directories over a bound local roster.

use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Change, Program, room_access, row_storage};
use crate::{Failure, Result, session_role::Session};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Directory {
    pub(super) destination: String,
    pub(super) relation: String,
    rooms: String,
    selection: String,
    favorites: String,
    selection_relation: String,
    favorite_relation: String,
    reference_field: String,
    argument: String,
    select: String,
    favorite: String,
}

impl Directory {
    pub(super) fn is_retained_home_binding(&self) -> bool {
        self.destination == "fabrichat"
            && self.relation == "rooms"
            && self.rooms == "rooms"
            && self.selection == "activeRoom"
            && self.favorites == "favorites"
            && self.selection_relation == "activations"
            && self.favorite_relation == "favorites"
            && self.reference_field == "roomId"
            && self.argument == "roomId"
            && self.select == "activateRoom"
            && self.favorite == "addFavorite"
    }

    pub(super) fn verify(&self, program: &Program) -> Result<()> {
        let fail = || Failure::new(409, "Invalid checked room directory");
        let tables = program.plan["tables"].as_object().ok_or_else(fail)?;
        let rooms = &program.plan["view"][&self.rooms];
        let selected = &program.plan["view"][&self.selection];
        let favorites = &program.plan["view"][&self.favorites];
        let relation = tables.get(&self.relation).ok_or_else(fail)?;
        let picks = tables.get(&self.selection_relation).ok_or_else(fail)?;
        let stars = tables.get(&self.favorite_relation).ok_or_else(fail)?;
        let names = [&self.rooms, &self.selection, &self.favorites];
        if !crate::directory::valid_name(&self.destination)
            || !program.private_space
            || program.predict
            || program.embedding.is_some()
            || program.observation.is_some()
            || program.compiled.has_scheduled_effects()
            || program.compiled.kept_flat_map().is_some()
            || super::child_viewers::enabled(program)
            || names
                .iter()
                .enumerate()
                .any(|(i, name)| names[..i].contains(name))
            || relation["fields"] != json!({"title":"string"})
            || program.plan["initial"][&self.relation]
                .as_object()
                .is_some_and(|rows| rows.keys().any(|key| key.starts_with("shared:")))
            || relation["read"] != "all"
            || relation["write"] != "owner"
            || rooms["$"] != "rows"
            || rooms["table"] != self.relation
            || rooms["project"] != json!(["$key", "title"])
            || picks["read"] != "self"
            || picks["write"] != "self"
            || stars["read"] != "issuer"
            || stars["write"] != "issuer"
            || picks["fields"][&self.reference_field] != "string"
            || stars["fields"][&self.reference_field] != "string"
            || selected
                != &json!({"$":"get","field":self.reference_field,
                                   "key":{"$":"actor"},"table":self.selection_relation})
            || favorites["rows"]["$"] != "map"
            || favorites["rows"]["rows"]["table"] != self.favorite_relation
            || favorites["rows"]["value"]["$key"]
                != json!({"$":"item","field":self.reference_field})
            || favorites["rows"]["value"].get("title").is_none()
        {
            return Err(fail());
        }
        let arg = json!({"$":"arg","name":self.argument});
        for (handler, output, key) in [
            (&self.select, &self.selection_relation, json!({"$":"actor"})),
            (
                &self.favorite,
                &self.favorite_relation,
                json!({"$":"key","parts":[{"$":"actor"},arg]}),
            ),
        ] {
            let statements = program.plan["events"][handler]
                .as_array()
                .ok_or_else(fail)?;
            if !statements.iter().any(|step| {
                step["op"] == "put"
                    && step["table"] == *output
                    && step["key"] == key
                    && step["fields"][&self.reference_field] == arg
            }) {
                return Err(fail());
            }
        }
        if program.plan["events"]
            .as_object()
            .ok_or_else(fail)?
            .values()
            .any(|event| {
                event
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|step| step["table"] == self.relation)
            })
        {
            return Err(fail());
        }
        Ok(())
    }

    pub(super) fn target<'a>(
        &self,
        program: &Program,
        action: &str,
        args: &'a serde_json::Map<String, Value>,
    ) -> Option<&'a str> {
        // Older compatible display editions enabled selection before favorites.
        let revision = program.field_lock.as_ref()?.get("revision")?.as_u64()?;
        (action == self.select
            || action == self.favorite && (!program.retained_room_directory || revision >= 9))
            .then(|| args.get(&self.argument)?.as_str())
            .flatten()
    }

    pub(super) fn admission(
        &self,
        tx: &Transaction<'_>,
        program: &Program,
        actor: &Session,
        key: &str,
    ) -> Result<Option<String>> {
        let Some(id) = key
            .strip_prefix("shared:")
            .and_then(|id| id.parse::<Uuid>().ok())
        else {
            return Ok(None);
        };
        if key != format!("shared:{id}")
            || super::has_cfc_metadata(tx)? && !program.retained_room_directory
        {
            return Ok(None);
        }
        if !room_access::bound(tx, id, &self.destination)? {
            return Ok(None);
        }
        room_access::admitted_title(tx, actor, id)
    }

    pub(super) fn project(
        &self,
        tx: &Transaction<'_>,
        program: &Program,
        actor: &Session,
        view: &mut Value,
    ) -> Result<()> {
        let shared = if super::has_cfc_metadata(tx)? && !program.retained_room_directory {
            Vec::new()
        } else {
            room_access::listed_for(tx, actor, &self.destination)?
        };
        let titles: std::collections::BTreeMap<_, _> = shared
            .iter()
            .map(|(key, title)| (key.as_str(), title))
            .collect();
        if view[&self.selection]
            .as_str()
            .is_some_and(|key| key.starts_with("shared:") && !titles.contains_key(key))
        {
            view[&self.selection] = Value::Null;
        }
        view[&self.favorites]
            .as_array_mut()
            .ok_or_else(|| Failure::internal("Missing directory favorites"))?
            .retain_mut(|favorite| {
                let Some(key) = favorite["$key"]
                    .as_str()
                    .filter(|key| key.starts_with("shared:"))
                else {
                    return true;
                };
                let Some(title) = titles.get(key) else {
                    return false;
                };
                favorite["title"] = json!(title);
                favorite["sharedRoom"] = json!(true);
                true
            });
        view[&self.rooms]
            .as_array_mut()
            .ok_or_else(|| Failure::internal("Missing directory rooms"))?
            .extend(
                shared
                    .into_iter()
                    .map(|(key, title)| json!({"$key":key,"title":title,"sharedRoom":true})),
            );
        Ok(())
    }

    pub(super) fn notify(
        &self,
        tx: &Transaction<'_>,
        program: &Program,
        workload: &str,
        actor: &str,
        room: Uuid,
        clear: bool,
    ) -> Result<Option<Change>> {
        if super::has_cfc_metadata(tx)? && !program.retained_room_directory
            || !room_access::bound(tx, room, &self.destination)?
        {
            return Ok(None);
        }
        if clear {
            let key = format!("shared:{room}");
            if row_storage::seek(tx, workload, actor, &self.selection_relation, actor)?.is_some_and(
                |row| row.get(&self.reference_field).and_then(Value::as_str) == Some(&key),
            ) {
                row_storage::write(tx, workload, actor, &self.selection_relation, actor, None)?;
            }
            let favorite = json!([actor, key]).to_string();
            row_storage::write(
                tx,
                workload,
                actor,
                &self.favorite_relation,
                &favorite,
                None,
            )?;
        }
        let modified = tx.execute(
            "UPDATE spaces SET revision=revision+1 WHERE workload=?1 AND scope=?2",
            params![workload, actor],
        )?;
        Ok((modified != 0).then(|| Change {
            workload: workload.into(),
            scope: actor.into(),
        }))
    }
}

const PERSONAL_DESTINATION_CONFLICT: &str =
    "The personal room destination already has a checked source";

pub(super) fn check_personal_destinations<'a>(
    programs: impl Iterator<Item = &'a Program>,
) -> Result<()> {
    let mut destinations = std::collections::BTreeSet::new();
    for binding in programs.filter_map(|program| program.personal_room_source.as_ref()) {
        if !destinations.insert(&binding.destination) {
            return Err(Failure::new(409, PERSONAL_DESTINATION_CONFLICT));
        }
    }
    Ok(())
}

/// A stored workload always keeps the same checked destinations and relation fields.
pub(super) fn pin(tx: &Transaction<'_>, workload: &str, program: &Program) -> Result<()> {
    let held: Option<String> = tx
        .query_row(
            "SELECT descriptor FROM crr_room_directory WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    let next = program
        .room_directory
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    if held
        .as_ref()
        .is_some_and(|stored| Some(stored) != next.as_ref())
    {
        return Err(Failure::new(
            409,
            "The stored room directory has a different binding",
        ));
    }
    if let Some(next) = next.filter(|_| held.is_none()) {
        tx.execute(
            "INSERT INTO crr_room_directory VALUES (?1,?2)",
            params![workload, next],
        )?;
    }
    let source: Option<String> = tx
        .query_row(
            "SELECT descriptor FROM crr_personal_room_source WHERE workload=?1",
            [workload],
            |row| row.get(0),
        )
        .optional()?;
    let next = program
        .personal_room_source
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    if source
        .as_ref()
        .is_some_and(|held| Some(held) != next.as_ref())
    {
        return Err(Failure::new(
            409,
            "The stored personal room source has a different binding",
        ));
    }
    if let (None, Some(next), Some(binding)) = (source, next, &program.personal_room_source) {
        if personal_source(tx, &binding.destination)?.is_some() {
            return Err(Failure::new(409, PERSONAL_DESTINATION_CONFLICT));
        }
        tx.execute(
            "INSERT INTO crr_personal_room_source VALUES (?1,?2,?3)",
            params![binding.destination, workload, next],
        )?;
    }
    Ok(())
}

/// A destination may use a single actor-owned source for its personal handles.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Personal {
    destination: String,
    relation: String,
    id_field: String,
    title_field: String,
}

impl Personal {
    pub(crate) fn is_retained_home_binding(&self) -> bool {
        self.destination == "fabrichat"
            && self.relation == "privateRooms"
            && self.id_field == "id"
            && self.title_field == "title"
    }

    pub(crate) fn verify(&self, program: &Program) -> Result<()> {
        let relation = &program.plan["tables"][&self.relation];
        if !crate::directory::valid_name(&self.destination)
            || !program.private_space
            || program.predict
            || relation["read"] != "issuer"
            || relation["write"] != "issuer"
            || relation["fields"][&self.id_field] != "string"
            || relation["fields"][&self.title_field] != "string"
            || relation["fields"]["issuer"] != "string"
            || self.id_field == self.title_field
            || self.id_field == "issuer"
            || self.title_field == "issuer"
        {
            return Err(Failure::new(409, "Invalid checked personal room source"));
        }
        Ok(())
    }
}

fn personal_source(db: &rusqlite::Connection, destination: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT workload FROM crr_personal_room_source WHERE destination=?1",
            [destination],
            |row| row.get(0),
        )
        .optional()?)
}

impl super::Store {
    pub(crate) fn personal_directory_change(
        &self,
        destination: &str,
        actor: &Session,
        instance: Option<crate::InstanceId>,
    ) -> Result<Option<Change>> {
        if !matches!(
            instance,
            Some(crate::InstanceId::Row(_) | crate::InstanceId::Legacy(_))
        ) {
            return Ok(None);
        }
        Ok(
            personal_source(&self.db, destination)?.map(|workload| Change {
                workload,
                scope: actor.id.clone(),
            }),
        )
    }
}

pub(super) fn personal_title(
    tx: &Transaction<'_>,
    programs: &std::collections::BTreeMap<String, Program>,
    destination: &str,
    target: &Program,
    actor: &Session,
    id: &str,
) -> Result<Option<String>> {
    if target.room_admission.is_none() {
        return Ok(None);
    }
    let source = personal_source(tx, destination)?;
    let Some(source) = source else {
        return Ok(None);
    };
    let Some((directory, binding)) = programs.get(&source).and_then(|directory| {
        let binding = directory.personal_room_source.as_ref()?;
        (binding.destination == destination).then_some((directory, binding))
    }) else {
        return Ok(None);
    };
    if super::has_cfc_metadata(tx)?
        && !(super::upgrade::retained_personal_destination(target)
            && directory.retained_personal_room_source)
    {
        return Ok(None);
    }
    let key = json!([actor.id, id]).to_string();
    Ok(
        row_storage::seek(tx, &source, &actor.id, &binding.relation, &key)?
            .filter(|row| {
                row.get("issuer").and_then(Value::as_str) == Some(&actor.id)
                    && row.get(&binding.id_field).and_then(Value::as_str) == Some(id)
            })
            .and_then(|row| {
                row.get(&binding.title_field)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
    )
}
