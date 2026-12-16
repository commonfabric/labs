//! Resolves names before binding reads and events to permanent instance IDs.

use std::collections::BTreeSet;

use commonfabric_core_address::parse_strict;
use commonfabric_core_protocol::payload::{Changes, Edit, Field, decode_projection};
use commonfabric_core_protocol::protocol::{
    Dictionaries, FrameMessage, ReadOptions, ServerMessage, SubscribeMessage, ViewWindow,
};
use commonfabric_core_protocol::{
    administration::on_branch,
    describe::{Describe, Described, Export, ExportKind},
    resolve::{Kind, Resolve, Resolved, ResolvedMessage, released_rows},
};

use crate::{Address, Client, Entity, Failure, Id, Json, Result, at, json, space, usage, values};

#[derive(Default)]
pub struct Read {
    pub count: Option<u32>,
    pub after: Option<Id>,
    pub projection: Option<Vec<u32>>,
    pub parameters: Vec<u8>,
}

/// One baseline or delta. `Edit::Existence` labels the view. Each
/// `Edit::Update` carries the row existence label and each field's labels.
/// An omitted row label on a delta leaves the prior label in force.
#[derive(Debug)]
pub struct Delivery {
    pub json: Json,
    pub changes: Changes<Field>,
}

pub(crate) struct Target {
    pub address: Address,
    pub instance: Id,
    pub description: Described,
    pub export: Export,
}

pub(crate) fn not_found(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<Failure>()
        .is_some_and(|f| f.0["status"] == "not-found")
}

impl Client {
    pub(crate) fn check_authority(&self, address: &Address) -> Result<()> {
        if address.authority() != &self.authority {
            return Err(usage("Address belongs to another deployment").into());
        }
        Ok(())
    }

    fn scoped(&self, bytes: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let bytes = bytes.ok_or("Invalid request")?;
        Ok(match self.branch {
            Some(n) => on_branch(bytes, n).ok_or("Invalid branch")?,
            None => bytes,
        })
    }

    pub(crate) async fn lookup(&mut self, address: &Address) -> Result<(Address, Id, Kind)> {
        self.check_authority(address)?;
        let request = Resolve {
            request_id: 1,
            address: address.to_string(),
        };
        let bytes = self.exchange(self.scoped(request.encode())?).await?;
        let Some(ResolvedMessage {
            seq,
            request_id: 1,
            result,
        }) = ResolvedMessage::decode(&bytes)
        else {
            return Err("Expected resolved".into());
        };
        self.sequence(seq)?;
        match result {
            Resolved::Found {
                kind,
                space: found,
                entity,
                canonical,
            } => {
                let canonical = parse_strict(&canonical)?;
                self.check_authority(&canonical)?;
                if found != space(address)? || found != space(&canonical)? {
                    return Err("Resolution changed space".into());
                }
                Ok((canonical, entity, kind))
            }
            Resolved::NotFound => {
                let mut reply = json!({"status":"not-found","address":address.to_string()});
                if address.entity() == Some(&Entity::Root) {
                    reply["message"] =
                        json!("No root instance is visible. Open an instance address directly.");
                }
                Err(Failure(reply).into())
            }
            Resolved::Unavailable { retry_after_ms } => {
                Err(Failure(json!({"status":"busy","retry_after_ms":retry_after_ms})).into())
            }
        }
    }

    pub async fn resolve(&mut self, address: &Address) -> Result<Json> {
        let (address, id, kind) = self.lookup(address).await?;
        let detail = match kind {
            Kind::Space => json!({"kind":"space"}),
            Kind::Instance { lineage, plan } => {
                json!({"kind":"instance","lineage":hex::encode(lineage.0),"plan_hash":hex::encode(plan.0)})
            }
            Kind::Export { export, what } => {
                json!({"kind":format!("{what:?}").to_lowercase(),"id":export})
            }
            Kind::Row | Kind::OwnedRow { .. } => json!({"kind":"row"}),
            Kind::Field { path } => {
                json!({"kind":"field","path":path.iter().map(|f|f.0).collect::<Vec<_>>()})
            }
        };
        Ok(
            json!({"status":"found","address":address.to_string(),"entity":hex::encode(id),"target":detail}),
        )
    }

    async fn interface(&mut self, address: &Address, instance: Id) -> Result<Described> {
        let request = Describe {
            request_id: 1,
            space: space(address)?,
            instance,
        };
        let bytes = self.exchange(self.scoped(request.encode())?).await?;
        let reply = Described::decode(&bytes)
            .filter(|m| m.request_id == 1)
            .ok_or("Expected described")?;
        self.sequence(reply.seq)?;
        Ok(reply)
    }

    async fn description(&mut self, address: &Address) -> Result<(Address, Id, Described)> {
        let (address, instance, kind) = self.lookup(address).await?;
        if !matches!(kind, Kind::Instance { .. } | Kind::Export { .. }) {
            return Err(usage("Expected instance address").into());
        }
        let d = self.interface(&address, instance).await?;
        Ok((address, instance, d))
    }

    /// Returns the interface with the instance's portable `existence.label`.
    pub async fn describe_labeled(&mut self, address: &Address) -> Result<Described> {
        Ok(self.description(address).await?.2)
    }

    pub async fn describe(&mut self, address: &Address) -> Result<Json> {
        let (address, instance, d) = self.description(address).await?;
        let exports = d
            .exports
            .iter()
            .map(|e| {
                let mut item = values::export(e);
                item["address"] =
                    json!(at(&address, Entity::Row(instance), vec![e.name.clone()])?.to_string());
                Ok(item)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({
            "status": "described", "address": address.to_string(),
            "lineage": hex::encode(d.lineage.0), "plan_hash": hex::encode(d.plan_hash.0),
            "existence":d.existence.as_ref().map(values::observation),
            "exports": exports
        }))
    }

    pub(crate) async fn target(&mut self, address: &Address, verb: bool) -> Result<Target> {
        let [name] = address.tokens() else {
            return Err(usage("Expected one export name").into());
        };
        let instance_address = at(
            address,
            address.entity().ok_or("Missing entity")?.clone(),
            vec![],
        )?;
        let (base, instance, description) = match self.lookup(&instance_address).await {
            Ok((base, instance, Kind::Instance { plan, .. })) => {
                let description = self.interface(&base, instance).await?;
                if description.plan_hash != plan {
                    return Err(Failure(json!({"status":"plan-changed"})).into());
                }
                (base, instance, description)
            }
            Ok(_) => return Err(usage("Expected instance").into()),
            // A sender can describe callable verbs on a known instance ID
            // even when the server withholds address resolution.
            Err(error) if verb && not_found(&*error) => {
                let Some(Entity::Row(id)) = instance_address.entity() else {
                    return Err(error);
                };
                let description = match self.interface(&instance_address, *id).await {
                    Err(e)
                        if e.downcast_ref::<Failure>()
                            .is_some_and(|f| f.0["class"] == "not-found") =>
                    {
                        return Err(error);
                    }
                    result => result?,
                };
                (instance_address.clone(), *id, description)
            }
            Err(error) => return Err(error),
        };
        let mut candidates = description
            .exports
            .iter()
            .filter(|e| e.name == *name && (e.kind == ExportKind::Verb) == verb);
        let export = candidates
            .next()
            .ok_or_else(|| {
                Failure(json!({
                    "status": "not-found", "address": address.to_string(),
                    "message": "No such visible export"
                }))
            })?
            .clone();
        if candidates.next().is_some() {
            return Err(usage("Ambiguous export").into());
        }
        Ok(Target {
            address: at(&base, Entity::Row(instance), vec![export.name.clone()])?,
            instance,
            description,
            export,
        })
    }

    pub async fn read(&mut self, address: &Address, options: Read) -> Result<Json> {
        Ok(self.read_labeled(address, options).await?.json)
    }

    /// Reads a single window with decoded kernel labels.
    pub async fn read_labeled(&mut self, address: &Address, options: Read) -> Result<Delivery> {
        let target = self.target(address, false).await?;
        self.subscribe_labeled(
            &target.address,
            target.instance,
            target.export.id,
            options,
            true,
        )
        .await
    }

    /// Reads the invitation before the recipient has access to resolve or describe.
    pub async fn preview(
        &mut self,
        address: &Address,
        id: [u8; 16],
        secret: Option<Vec<u8>>,
    ) -> Result<Json> {
        Ok(self.preview_labeled(address, id, secret).await?.json)
    }

    /// Reads an invitation with labels before the recipient has membership.
    pub async fn preview_labeled(
        &mut self,
        address: &Address,
        id: [u8; 16],
        secret: Option<Vec<u8>>,
    ) -> Result<Delivery> {
        self.check_authority(address)?;
        let Some(Entity::Row(instance)) = address.entity() else {
            return Err(
                usage("Supply the canonical space instance address from the issuer").into(),
            );
        };
        let parameters = values::preview(id, secret)?;
        let mut delivery = self
            .subscribe_labeled(
                address,
                *instance,
                5,
                Read {
                    parameters,
                    ..Default::default()
                },
                true,
            )
            .await?;
        delivery.json["preview"] = preview_terms(&delivery.changes)?;
        Ok(delivery)
    }

    pub(crate) async fn subscribe(
        &mut self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
    ) -> Result<Json> {
        Ok(self
            .subscribe_labeled(address, instance, view, read, once)
            .await?
            .json)
    }

    async fn subscribe_labeled(
        &mut self,
        address: &Address,
        instance: Id,
        view: u32,
        read: Read,
        once: bool,
    ) -> Result<Delivery> {
        let count = read.count.unwrap_or(100.min(self.limits.window));
        if count == 0 || count > self.limits.window {
            return Err(usage("Window outside session limits").into());
        }
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: space(address)?.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: read.parameters,
            window: ViewWindow {
                cursor: read.after.map(Vec::from).unwrap_or_default(),
                count,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        };
        let bytes = self
            .exchange(request.encode_scoped(
                &ReadOptions {
                    once,
                    projection: read.projection,
                    ..Default::default()
                },
                self.branch,
            )?)
            .await?;
        let (ServerMessage::First(first), generation) = ServerMessage::decode_positioned(&bytes)?
        else {
            return Err("Expected first".into());
        };
        self.sequence(first.seq)?;
        if first.request_id != 1 || first.sub_id != 1 {
            return Err("Unexpected subscription".into());
        }
        delivery(
            address,
            &first.rows,
            false,
            first.positions,
            generation,
            &first.dictionaries,
        )
    }

    /// Streams the baseline and all subsequent changes on a dedicated session.
    pub async fn follow(
        self,
        address: &Address,
        options: Read,
        mut emit: impl FnMut(Json) -> Result<()>,
    ) -> Result<()> {
        self.follow_labeled(address, options, |delivery| emit(delivery.json))
            .await
    }

    /// Streams decoded labels alongside the baseline and each subsequent delta.
    pub async fn follow_labeled(
        mut self,
        address: &Address,
        options: Read,
        mut emit: impl FnMut(Delivery) -> Result<()>,
    ) -> Result<()> {
        let t = self.target(address, false).await?;
        emit(
            self.subscribe_labeled(&t.address, t.instance, t.export.id, options, false)
                .await?,
        )?;
        loop {
            let bytes = self.receive().await?;
            let (message, generation) = ServerMessage::decode_positioned(&bytes)?;
            match message {
                ServerMessage::First(m) if m.sub_id == 1 => {
                    self.sequence(m.seq)?;
                    emit(delivery(
                        &t.address,
                        &m.rows,
                        false,
                        m.positions,
                        generation,
                        &m.dictionaries,
                    )?)?
                }
                ServerMessage::Frame(m) => {
                    self.sequence(m.seq)?;
                    if !FrameMessage::decode_batch(&bytes)?.1.is_empty() {
                        return Err(Failure(json!({"status":"refused"})).into());
                    }
                    for d in m.deltas {
                        if d.sub_id != 1 {
                            return Err("Unexpected subscription".into());
                        }
                        emit(delivery(
                            &t.address,
                            &d.delta,
                            true,
                            d.positions,
                            generation,
                            &m.dictionaries,
                        )?)?
                    }
                }
                _ => return Err("Unexpected subscription message".into()),
            }
        }
    }
}

/// Decodes the fixed SHARE-11 projection without a member-only description.
fn preview_terms(changes: &Changes<Field>) -> Result<Json> {
    use commonfabric_core_identity::MlDsa65Did;
    use commonfabric_core_protocol::outcome::Value;

    let mut rows = changes.values().flatten().filter_map(|edit| match edit {
        Edit::Update { fields, .. } => Some(fields),
        _ => None,
    });
    let (Some(fields), None) = (rows.next(), rows.next()) else {
        return Err("Expected one invitation".into());
    };
    let field = |id| fields.get(&id)?.as_ref()?.value.as_ref();
    let (
        Some(Value::Bytes(note)),
        Some(Value::Enum(role)),
        Some(Value::Int(expires)),
        Some(Value::Bytes(issuer)),
    ) = (field(1), field(2), field(3), field(4))
    else {
        return Err("Invalid invitation".into());
    };
    let role = match role {
        1 => "reader",
        2 => "writer",
        _ => return Err("Invalid invitation role".into()),
    };
    let mut terms = json!({
        "issuer": MlDsa65Did::from_digest(issuer.as_slice().try_into()?).as_str(),
        "role":role, "expires_at_ms":expires, "note":std::str::from_utf8(note)?,
    });
    for (id, name) in [(5, "root_lineage"), (6, "space_name"), (7, "inviter_name")] {
        match field(id) {
            None => (),
            Some(Value::Bytes(bytes)) if id == 5 => terms[name] = json!(hex::encode(bytes)),
            Some(Value::Bytes(bytes)) => terms[name] = json!(std::str::from_utf8(bytes)?),
            _ => return Err("Invalid invitation field".into()),
        }
    }
    Ok(terms)
}

/// Keeps the order of placements, removals and partial field updates on the wire.
fn edits(address: &Address, changes: &Changes<Field>) -> Result<Vec<Json>> {
    let mut edits = Vec::new();
    for ((view, slot), changes) in changes {
        for change in changes {
            let (id, mut item) = match change {
                Edit::Existence(_) => continue,
                Edit::Remove(id) => (id, json!({"op":"remove"})),
                Edit::Place { id, at } => (id, json!({"op":"place","at":at})),
                Edit::Update { id, fields, .. } => {
                    let mut decoded = serde_json::Map::new();
                    let mut removed = Vec::new();
                    for (key, field) in fields {
                        if let Some(field) = field {
                            let value = field
                                .value
                                .as_ref()
                                .map(|v| values::output(v, address))
                                .transpose()?
                                .unwrap_or_default();
                            decoded.insert(key.to_string(), value);
                        } else {
                            removed.push(key);
                        }
                    }
                    (
                        id,
                        json!({"op":"update","fields":decoded,"removed":removed}),
                    )
                }
            };
            item["address"] = json!(at(address, Entity::Row(*id.as_bytes()), vec![])?.to_string());
            item["view"] = json!(view.0);
            item["slot"] = json!(slot);
            edits.push(item);
        }
    }
    Ok(edits)
}

fn delivery(
    address: &Address,
    bytes: &[u8],
    delta: bool,
    positions: commonfabric_core_protocol::protocol::Positions,
    generation: Option<u64>,
    dictionaries: &Dictionaries,
) -> Result<Delivery> {
    let changes = decode_projection(bytes, delta).ok_or("Invalid view projection")?;
    let mut seen = BTreeSet::new();
    let rows = released_rows(bytes, delta)
        .ok_or("Invalid row projection")?
        .into_iter()
        .filter(|id| seen.insert(*id))
        .map(|id| Ok(at(address, Entity::Row(id), vec![])?.to_string()))
        .collect::<Result<Vec<_>>>()?;
    let json = json!({
        "status": if delta { "delta" } else { "first" },
        "address": address.to_string(), "position": positions.space,
        "user_position": positions.user, "generation": generation, "rows": rows,
        "edits": edits(address, &changes)?,
        "projection": hex::encode(bytes), "identifiers": hex::encode(&dictionaries.identifiers),
        "labels": hex::encode(&dictionaries.labels)
    });
    Ok(Delivery { json, changes })
}
