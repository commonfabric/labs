//! Client-side construction of publication statements and unreviewed
//! owner calls. Only the session's local key signs a publication.

use std::{collections::BTreeMap, ops::ControlFlow};

use commonfabric_core_identity::{
    Kind, MlDsa65Did,
    releases::{
        Action, PublicationStatement, Replacement, SignedStatement, Statement, verify_statement,
    },
};
use commonfabric_core_protocol::{outcome::Value, space::arguments};

use crate::{
    Address, Client, Credentials, Delivery, Described, Entity, Failure, Id, Json, Read, Result, at,
    fixed, json, now, parse_lenient, read::not_found, space, usage,
};
pub use commonfabric_core_protocol::admin::{Apply, Audience, Mode, Settings};
pub use commonfabric_core_protocol::lifecycle::RootPurpose;

/// The absence of a target denotes a standing follow.
pub struct Source {
    pub address: Address,
    pub lineage: Id,
    pub publisher: MlDsa65Did,
}

pub struct Publish {
    pub audience: Option<Audience>,
    pub base: u64,
    pub offer_source: bool,
}

pub(crate) fn space_id(base: &Address) -> Result<Id> {
    if base.entity().is_some() || !base.tokens().is_empty() {
        return Err(usage("Expected space address").into());
    }
    space(base)
}

fn export(base: &Address, name: &str) -> Result<Address> {
    space_id(base)?;
    at(base, Entity::SpaceInstance, vec![name.into()])
}

fn follow_args(source: Option<&Source>, settings: Settings) -> Result<Json> {
    let mut args = json!({"mode":settings.mode as u32, "holdMs":hex::encode(settings.hold_ms.to_le_bytes()),"keepsSource":settings.keeps_source});
    if let Some(source) = source {
        args["lineage"] = json!(hex::encode(source.lineage));
        args["sourceAddress"] = json!(source.address.to_string());
        args["sourceSpace"] = json!(hex::encode(space_id(&source.address)?));
        args["publisher"] = json!(hex::encode(source.publisher.digest()));
    }
    Ok(args)
}

fn apply_args(lineage: Id, target: Apply) -> Result<Json> {
    let mut args = json!({"lineage":hex::encode(lineage)});
    match target {
        Apply::Release(0) => return Err(usage("Expected a positive release number").into()),
        Apply::Release(n) => args["number"] = json!(hex::encode(n.to_le_bytes())),
        Apply::Replacement(hash) => args["deprecation"] = json!(hex::encode(hash)),
    }
    Ok(args)
}

fn parameters(lineage: Id) -> Result<Vec<u8>> {
    let record =
        arguments(&[(1, Value::Bytes(lineage.to_vec()))].into()).ok_or("Invalid lineage")?;
    // A positional query omits the field ID of the reserved argument.
    Ok([&record[..4], &record[8..]].concat())
}

fn sign(
    credentials: &Credentials,
    publisher: &MlDsa65Did,
    source: Id,
    lineage: Id,
    previous: Option<&SignedStatement>,
    action: Action,
) -> Result<SignedStatement> {
    if credentials
        .chain
        .iter()
        .any(|link| link.kind == Kind::ActsFor)
    {
        return Err(usage("Publishing requires a represents-only session").into());
    }
    let last = match previous.map(|s| &s.statement) {
        None => 0,
        Some(Statement::Publication(p))
            if p.source_space.digest() == source
                && p.lineage == lineage
                && p.next_publisher() == publisher =>
        {
            p.number
        }
        _ => return Err("Unexpected publication head".into()),
    };
    let number = if matches!(action, Action::Release { .. }) {
        last.checked_add(1).ok_or("Release number overflow")?
    } else {
        last
    };
    let signed = Statement::Publication(PublicationStatement {
        publisher: publisher.clone(),
        source_space: MlDsa65Did::from_digest(source),
        lineage,
        number,
        previous: previous.map(SignedStatement::digest).transpose()?,
        chain: credentials.chain.clone(),
        action,
    })
    .sign(&credentials.signer)?;
    verify_statement(&signed, previous, publisher, now())?;
    Ok(signed)
}

fn field<'a>(row: &'a Json, id: &str) -> Result<&'a str> {
    row[id]
        .as_str()
        .ok_or_else(|| format!("Missing catalog field {id}").into())
}

fn release(row: &Json, options: &Publish) -> Result<Action> {
    let hashes = hex::decode(field(row, "8")?)?;
    if !hashes.len().is_multiple_of(32) {
        return Err("Invalid subplan hashes".into());
    }
    Ok(Action::Release {
        plan: fixed(field(row, "2")?)?,
        revision: row["3"].as_u64().ok_or("Missing revision")?,
        lock: fixed(field(row, "7")?)?,
        subplans: hashes.as_chunks::<32>().0.to_vec(),
        bundle: if options.offer_source {
            Some(fixed(field(row, "5")?)?)
        } else {
            None
        },
        base: options.base,
        issued_at_ms: 0,
    })
}

/// Reads and verifies every statement, controls included, before choosing a
/// release by the publisher at the head of the chain.
async fn verify_history(
    installed: Option<Id>,
    source: Id,
    lineage: Id,
    mut page: impl AsyncFnMut(Option<Id>) -> Result<Json>,
) -> Result<Json> {
    let mut previous = None;
    let mut live = BTreeMap::new();
    let mut after = None;
    loop {
        let window = page(after).await?;
        if window["status"] != "first" {
            return Err("Expected a release baseline".into());
        }
        // The directory appends its continuation byte to the identifiers.
        let identifiers = hex::decode(
            window["identifiers"]
                .as_str()
                .ok_or("Missing release identifiers")?,
        )?;
        let more = match identifiers.last() {
            Some(0) => false,
            Some(1) => true,
            _ => return Err("Invalid release continuation".into()),
        };
        let rows = window["rows"].as_array().ok_or("Missing release rows")?;
        if rows.is_empty() && (more || after.is_some()) {
            return Err("Incomplete release history".into());
        }
        let mut updates = window["edits"]
            .as_array()
            .ok_or("Missing release edits")?
            .iter()
            .filter(|edit| edit["op"] == "update");
        for address in rows {
            let edit = updates.next().ok_or("Missing release statement")?;
            if edit["address"] != *address {
                return Err("Unexpected release row".into());
            }
            let row = &edit["fields"];
            let recorded = row["2"].as_u64().ok_or("Missing recording time")?;
            let signed = SignedStatement::decode(&hex::decode(field(row, "1")?)?)?;
            let Statement::Publication(p) = &signed.statement else {
                return Err("Expected a publication statement".into());
            };
            if p.source_space.digest() != source || p.lineage != lineage {
                return Err("Unexpected release source or lineage".into());
            }
            verify_statement(&signed, previous.as_ref(), &p.publisher, recorded)?;
            match &p.action {
                Action::Release { base, plan, .. }
                    if installed.map_or(*base == 0, |hash| hash == *plan) =>
                {
                    live.insert(p.number, p.publisher.digest());
                }
                Action::Retract { target, .. } => {
                    live.remove(target);
                }
                _ => {}
            }
            previous = Some(signed);
        }
        if updates.next().is_some() {
            return Err("Unexpected release statement".into());
        }
        if !more {
            break;
        }
        let last = rows
            .last()
            .and_then(Json::as_str)
            .ok_or("Missing release cursor")?;
        let cursor = parse_lenient(last, None)?;
        let Some(Entity::Row(id)) = cursor.entity() else {
            return Err("Invalid release cursor".into());
        };
        if after == Some(*id) {
            return Err("Repeated release cursor".into());
        }
        after = Some(*id);
    }
    let Some(Statement::Publication(head)) = previous.map(|signed| signed.statement) else {
        return Err(Failure(json!({"status":"not-found"})).into());
    };
    let publisher = head.next_publisher();
    let number = live
        .into_iter()
        .rev()
        .find_map(|(number, owner)| (owner == publisher.digest()).then_some(number));
    Ok(json!({"publisher":publisher.as_str(),"number":number}))
}

/// How often a search goes back without finding a new row before it fails.
const MAX_STEPS_BACK: usize = 64;

/// Searches a list of the space instance, page by page, for a row of the
/// lineage. The server refuses a page after a row that was removed since, so
/// the search then goes on from an earlier row.
struct Search<A> {
    column: &'static str,
    lineage: String,
    accept: A,
    /// The rows that were read, without those that it went back over.
    path: Vec<Id>,
    seen: std::collections::BTreeSet<Id>,
    /// How many rows it goes back if the next page is refused.
    back: usize,
    /// How often it went back since the last new row.
    steps_back: usize,
}

impl<A: Fn(&Json) -> bool> Search<A> {
    fn new(name: &str, lineage: Id, accept: A) -> Self {
        Self {
            column: match name {
                "instances" => "2",
                "follows" => "4",
                _ => "1",
            },
            lineage: hex::encode(lineage),
            accept,
            path: vec![],
            seen: Default::default(),
            back: 1,
            steps_back: 0,
        }
    }

    /// The row that the next page begins after.
    fn after(&self) -> Option<Id> {
        self.path.last().copied()
    }

    /// Takes the page after [`Self::after`]. Ends with the row, or with nothing
    /// if the list has none.
    fn take(&mut self, page: Result<Json>) -> Result<ControlFlow<Option<Json>>> {
        let after = self.after();
        let window = match page {
            Err(error)
                if after.is_some() && self.steps_back < MAX_STEPS_BACK && not_found(&*error) =>
            {
                self.steps_back += 1;
                self.path
                    .truncate(self.path.len().saturating_sub(self.back));
                self.back *= 2;
                return Ok(ControlFlow::Continue(()));
            }
            page => page?,
        };
        self.back = 1;
        let mut placed = Vec::new();
        for edit in window["edits"].as_array().ok_or("Missing catalog edits")? {
            let fields = &edit["fields"];
            if edit["op"] == "update"
                && fields[self.column] == self.lineage.as_str()
                && (self.accept)(fields)
            {
                return Ok(ControlFlow::Break(Some(fields.clone())));
            }
            if edit["op"] == "place" {
                let row = parse_lenient(field(edit, "address")?, None)?;
                let Some(Entity::Row(id)) = row.entity() else {
                    return Err("Invalid row address".into());
                };
                placed.push((edit["at"].as_u64().ok_or("Missing row index")?, *id));
            }
        }
        // A page can end before its count where the values are long. The server
        // says of each page of these lists whether more rows follow. Without that,
        // a page that was cut would look like the end of the list.
        if !window["more"].as_bool().ok_or("Missing continuation")? {
            return Ok(ControlFlow::Break(None));
        }
        placed.sort();
        if placed.last().is_none_or(|(_, id)| after == Some(*id)) {
            return Err("Repeated catalog cursor".into());
        }
        for (_, id) in placed {
            self.path.push(id);
            if self.seen.insert(id) {
                self.steps_back = 0;
            }
        }
        Ok(ControlFlow::Continue(()))
    }
}

impl Client {
    /// Returns the publication for a purpose in the signed description.
    /// An absent list selects the lineage-only setup protocol.
    pub fn default_root(&self, purpose: RootPurpose) -> Result<Option<Source>> {
        let Some(roots) = self
            .system_patterns
            .as_ref()
            .and_then(|s| s.get("default_roots"))
        else {
            return Ok(None);
        };
        let root = &roots[json!(purpose).as_str().expect("purpose name")];
        let source = &root["source"];
        if source["publisher"] != self.deployment.as_str() || !root["inputs"].is_object() {
            return Err("Invalid default root".into());
        }
        let space: MlDsa65Did = source["space"]
            .as_str()
            .ok_or("Missing root source")?
            .parse()?;
        Ok(Some(Source {
            address: Address::new(
                self.authority.clone(),
                Some(space.to_string()),
                None,
                vec![],
            )?,
            lineage: fixed(root["lineage"].as_str().ok_or("Missing root lineage")?)?,
            publisher: self.deployment.clone(),
        }))
    }

    /// Resolves a system publication at this session's signed deployment.
    pub fn system_source(&self, name: &str, lineage: Id) -> Option<Source> {
        let listing = self.system_patterns.as_ref()?;
        if listing[name] != hex::encode(lineage) || listing["publisher"] != self.deployment.as_str()
        {
            return None;
        }
        let space: MlDsa65Did = listing["space"].as_str()?.parse().ok()?;
        Some(Source {
            address: Address::new(
                self.authority.clone(),
                Some(space.to_string()),
                None,
                vec![],
            )
            .ok()?,
            lineage,
            publisher: self.deployment.clone(),
        })
    }

    async fn owner_call(&mut self, base: &Address, verb: &str, args: Json, id: Id) -> Result<Json> {
        self.call(&export(base, verb)?, args, id, &mut |_| {
            Err("Unexpected review challenge".into())
        })
        .await
    }

    /// Records a lineage or standing follow without a terminal gesture.
    pub async fn follow_releases(
        &mut self,
        base: &Address,
        source: Option<&Source>,
        settings: Settings,
        id: Id,
    ) -> Result<Json> {
        let mut args = follow_args(source, settings)?;
        if let Some(s) = source
            && self.credentials.signer.did() == &self.principal
        {
            let mut proof = self.principal.digest().to_vec();
            proof.extend((now() + 3_600_000).to_le_bytes());
            let claim = [
                b"cf-row/releases/viewer-v2\0".as_slice(),
                &self.deployment.digest(),
                &space_id(&s.address)?,
                &s.lineage,
                &proof,
            ]
            .concat();
            // The signature follows the claim, and the issuer's key follows it.
            proof.extend(self.credentials.signer.try_sign(&claim)?);
            proof.extend(self.credentials.signer.public_key());
            args["viewerProof"] = json!(hex::encode(proof));
        }
        self.owner_call(base, "follow", args, id).await
    }

    pub async fn unfollow(&mut self, base: &Address, lineage: Option<Id>, id: Id) -> Result<Json> {
        let args = lineage.map_or_else(|| json!({}), |l| json!({"lineage":hex::encode(l)}));
        self.owner_call(base, "unfollow", args, id).await
    }

    pub async fn apply(
        &mut self,
        base: &Address,
        lineage: Id,
        target: Apply,
        id: Id,
    ) -> Result<Json> {
        self.owner_call(base, "apply", apply_args(lineage, target)?, id)
            .await
    }

    pub async fn publications(&mut self, base: &Address) -> Result<Json> {
        self.read(&export(base, "publications")?, Read::default())
            .await
    }

    pub async fn releases(&mut self, base: &Address, lineage: Id) -> Result<Json> {
        self.release_page(base, lineage, None).await
    }

    /// Verifies the whole publication history of a lineage and returns the
    /// publisher at its head, with the newest release that publisher made that
    /// a new installation can use, as `number`. That release starts from no
    /// earlier plan and is not retracted. `number` is null when there is none.
    pub async fn initial_release(&mut self, base: &Address, lineage: Id) -> Result<Json> {
        verify_history(None, space_id(base)?, lineage, async |after| {
            self.release_page(base, lineage, after).await
        })
        .await
    }

    /// Checks an installed plan against the signed releases of the advertised
    /// publisher. An owner can save unrelated code under the same lineage.
    pub async fn published_plan(&mut self, source: &Source, plan: Id) -> Result<bool> {
        let lineage = source.lineage;
        let history = verify_history(
            Some(plan),
            space_id(&source.address)?,
            lineage,
            async |after| self.release_page(&source.address, lineage, after).await,
        )
        .await?;
        Ok(history["publisher"] == source.publisher.as_str() && history["number"].is_u64())
    }

    /// Reads one row through a reference that this session received. The
    /// server checks that the session can still read it (READ-13).
    pub async fn read_row(&mut self, reference: &Address) -> Result<Delivery> {
        let (Some(Entity::Row(id)), Some(_), []) =
            (reference.entity(), reference.space(), reference.tokens())
        else {
            return Err(usage("Expected a row reference").into());
        };
        let read = Read {
            count: Some(1),
            parameters: parameters(*id)?,
            ..Default::default()
        };
        let view = at(reference, Entity::SpaceInstance, vec!["row".into()])?;
        self.read_labeled(&view, read).await
    }

    async fn release_page(
        &mut self,
        base: &Address,
        lineage: Id,
        after: Option<Id>,
    ) -> Result<Json> {
        let read = Read {
            after,
            parameters: parameters(lineage)?,
            ..Default::default()
        };
        if let Some(Entity::Row(instance)) = base.entity() {
            self.check_authority(base)?;
            return self.subscribe(base, *instance, 16, read, true).await;
        }
        let (address, instance, _) = self.lookup(&export(base, "releases")?).await?;
        self.subscribe(&address, instance, 16, read, true).await
    }

    pub async fn follows(&mut self, base: &Address) -> Result<Json> {
        let mut result = self
            .read(&export(base, "follows")?, Read::default())
            .await?;
        for edit in result["edits"].as_array_mut().ok_or("Missing follows")? {
            if let Some(records) = edit["fields"]["16"].as_array() {
                let mut upgrades = Vec::new();
                for record in records {
                    let bytes = hex::decode(record.as_str().ok_or("Missing upgrade bytes")?)?;
                    let signed = SignedStatement::decode_stored(&bytes)?;
                    verify_statement(&signed, None, &self.deployment, 0)?;
                    let Statement::Upgrade(u) = signed.statement else {
                        return Err("Expected upgrade".into());
                    };
                    if u.space.digest() != space(base)?
                        || hex::encode(u.follow_id) != edit["fields"]["7"]
                    {
                        return Err("Unexpected upgrade target".into());
                    }
                    upgrades.push(json!({"number":u.number,"position":u.position,"difference":hex::encode(u.difference),"reach":hex::encode(u.reach)}));
                }
                edit["upgrades"] = json!(upgrades);
            }
        }
        Ok(result)
    }

    /// Reads through the bounded catalog windows before deciding that a
    /// publication is absent. A stale head still fails the writer guard.
    pub async fn catalog_row(
        &mut self,
        base: &Address,
        name: &str,
        lineage: Id,
    ) -> Result<Option<Json>> {
        self.find_catalog_row(base, name, lineage, |_| true).await
    }

    /// Only an active follow of this publication can resume its installation.
    pub async fn follows_source(&mut self, base: &Address, source: &Source) -> Result<bool> {
        let address = hex::encode(space_id(&source.address)?);
        let publisher = hex::encode(source.publisher.digest());
        Ok(self
            .find_catalog_row(base, "follows", source.lineage, |row| {
                row["3"] == true && row["5"] == address && row["6"] == publisher
            })
            .await?
            .is_some())
    }

    pub async fn root_instance(&mut self, base: &Address, lineage: Id) -> Result<Option<Json>> {
        self.find_catalog_row(base, "instances", lineage, |row| row["6"] == true)
            .await
    }

    /// Finds the instance of the lineage whose plan the server supplies. The
    /// lineage alone does not say who supplies a plan.
    pub async fn supplied_instance(
        &mut self,
        base: &Address,
        lineage: Id,
    ) -> Result<Option<(Address, Described)>> {
        let listed = std::sync::Mutex::new(vec![]);
        self.find_catalog_row(base, "instances", lineage, |row| {
            listed.lock().unwrap().push(row["1"].clone());
            false
        })
        .await?;
        for id in listed.into_inner()? {
            let id = fixed(id.as_str().ok_or("Missing instance")?)?;
            let address = at(base, Entity::Row(id), vec![])?;
            let described = match self.describe_labeled(&address).await {
                // An instance can be removed after it was listed.
                Err(e) if not_found(&*e) => continue,
                described => described?,
            };
            if described.system && described.lineage.0 == lineage {
                return Ok(Some((address, described)));
            }
        }
        Ok(None)
    }

    async fn find_catalog_row(
        &mut self,
        base: &Address,
        name: &str,
        lineage: Id,
        accept: impl Fn(&Json) -> bool,
    ) -> Result<Option<Json>> {
        let address = export(base, name)?;
        let count = self.limits.window.min(100);
        let mut search = Search::new(name, lineage, accept);
        loop {
            let read = Read {
                count: Some(count),
                after: search.after(),
                ..Default::default()
            };
            let page = self.read(&address, read).await;
            if let ControlFlow::Break(found) = search.take(page)? {
                return Ok(found);
            }
        }
    }

    async fn send_statement(
        &mut self,
        base: &Address,
        lineage: Id,
        action: Action,
        audience: Option<Audience>,
        id: Id,
    ) -> Result<Json> {
        let head = self.catalog_row(base, "publications", lineage).await?;
        let previous = head
            .as_ref()
            .map(|row| -> Result<_> {
                Ok(SignedStatement::decode_stored(&hex::decode(field(
                    row, "7",
                )?)?)?)
            })
            .transpose()?;
        if previous.is_none() != audience.is_some() {
            return Err(usage(
                "Specify --audience only on the first publish, where it is required",
            )
            .into());
        }
        let name = match action {
            Action::Release { .. } => "publish",
            Action::Retract { .. } => "retract",
            Action::Deprecate { .. } => "deprecate",
            Action::HandOver { .. } => "hand-over",
        };
        let signed = sign(
            &self.credentials,
            &self.principal,
            space_id(base)?,
            lineage,
            previous.as_ref(),
            action,
        )?;
        let mut args = json!({"statement":hex::encode(signed.encode()?)});
        if let Some(a) = audience {
            args["audience"] = json!(a as u32)
        }
        self.owner_call(base, name, args, id).await
    }

    /// Reports the running plan's reach changes before signing the release.
    pub async fn publish(
        &mut self,
        base: &Address,
        lineage: Id,
        options: Publish,
        id: Id,
        report: impl FnOnce(&str),
    ) -> Result<Json> {
        let row = self
            .catalog_row(base, "lineages", lineage)
            .await?
            .ok_or("Lineage is not installed")?;
        let action = release(&row, &options)?;
        report(field(&row, "9")?);
        self.send_statement(base, lineage, action, options.audience, id)
            .await
    }

    pub async fn retract(
        &mut self,
        base: &Address,
        lineage: Id,
        target: u64,
        reason: String,
        id: Id,
    ) -> Result<Json> {
        self.send_statement(
            base,
            lineage,
            Action::Retract {
                target,
                reason,
                issued_at_ms: 0,
            },
            None,
            id,
        )
        .await
    }

    pub async fn deprecate(
        &mut self,
        base: &Address,
        lineage: Id,
        note: String,
        replacement: Option<Replacement>,
        id: Id,
    ) -> Result<Json> {
        self.send_statement(
            base,
            lineage,
            Action::Deprecate { note, replacement },
            None,
            id,
        )
        .await
    }

    pub async fn hand_over(
        &mut self,
        base: &Address,
        lineage: Id,
        successor: MlDsa65Did,
        id: Id,
    ) -> Result<Json> {
        self.send_statement(base, lineage, Action::HandOver { successor }, None, id)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::{Delegation, Scope, SigningKey};
    use commonfabric_core_ir::plan::WorkCounts;
    use commonfabric_core_protocol::admin::{VERBS, Verb};
    use commonfabric_core_protocol::{
        describe::{Export, ExportKind, Field, Type},
        space::{read_arguments, reviewed_verb},
    };

    fn encode(verb: Verb, args: Json) -> std::collections::BTreeMap<u32, Value> {
        let (name, _, columns) = VERBS.iter().find(|(_, v, _)| *v == verb).unwrap();
        assert!(reviewed_verb(verb as u32).is_none());
        let event = Type::Record(
            columns
                .iter()
                .enumerate()
                .map(|(i, (n, ty))| Field {
                    id: i as u32 + 1,
                    name: n.trim_end_matches('?').into(),
                    optional: n.ends_with('?'),
                    label: "public".into(),
                    ty: Type::Scalar((*ty).into()),
                })
                .collect(),
        );
        let export = Export {
            id: verb as u32,
            name: (*name).into(),
            kind: ExportKind::Verb,
            description: None,
            parameters: vec![],
            rows: None,
            event: Some(event),
            result: None,
            effects: vec![],
            requirements: vec![],
            needs_person: false,
            callable: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 1,
            },
        };
        read_arguments(&crate::values::reserved(&export, &args).unwrap()).unwrap()
    }

    #[test]
    fn specific_and_standing_terms_and_apply_use_the_reserved_abi() {
        let did = MlDsa65Did::from_digest([2; 32]);
        let source = Source {
            address: parse_lenient(&format!("cf://example.com/{did}"), None).unwrap(),
            lineage: [4; 32],
            publisher: MlDsa65Did::from_digest([3; 32]),
        };
        let settings = Settings {
            mode: Mode::Review,
            hold_ms: u64::MAX,
            keeps_source: true,
        };
        let terms = encode(Verb::Follow, follow_args(Some(&source), settings).unwrap());
        assert_eq!(terms[&1], Value::Bytes(vec![4; 32]));
        assert_eq!(terms[&2], Value::Bytes(vec![2; 32]));
        assert_eq!(terms[&3], Value::Bytes(vec![3; 32]));
        assert_eq!(terms[&4], Value::Enum(1));
        assert_eq!(terms[&5], Value::Bytes(vec![255; 8]));
        assert_eq!(terms[&6], Value::Bool(true));
        assert_eq!(
            terms[&7],
            Value::text(&source.address.to_string().as_str().into())
        );
        assert_eq!(
            encode(Verb::Follow, follow_args(None, settings).unwrap()).len(),
            3
        );
        assert!(encode(Verb::Unfollow, json!({})).is_empty());
        let release = encode(
            Verb::Apply,
            apply_args([3; 32], Apply::Release(513)).unwrap(),
        );
        assert_eq!(release[&2], Value::Bytes(513u64.to_le_bytes().to_vec()));
        let map = encode(
            Verb::Apply,
            apply_args([3; 32], Apply::Replacement([4; 32])).unwrap(),
        );
        assert!(!map.contains_key(&2));
        assert_eq!(map[&3], Value::Bytes(vec![4; 32]));
        assert_eq!(&parameters([8; 32]).unwrap()[9..], &[8; 32]);
    }

    #[test]
    fn client_signs_running_compile_and_chains_controls_with_the_session_key() {
        let root = SigningKey::from_seed(&[1; 32]);
        let device = SigningKey::from_seed(&[2; 32]);
        let link = |kind| {
            Delegation::issue(
                &root,
                device.did().clone(),
                Some(SigningKey::from_seed(&[99; 32]).did().clone()),
                kind,
                Scope::ALL,
                now() - 1000,
                Some(now() + 60000),
            )
            .unwrap()
        };
        let agent = link(Kind::ActsFor);
        let mut credentials = Credentials {
            chain: vec![link(Kind::Represents)],
            signer: device,
            scope: None,
            deployment: None,
        };
        let row = json!({"2":hex::encode([1;32]),"3":8,"5":hex::encode([2;32]),"7":hex::encode([4;32]),"8":hex::encode([5;64])});
        let action = release(
            &row,
            &Publish {
                audience: Some(Audience::Members),
                base: 0,
                offer_source: true,
            },
        )
        .unwrap();
        let first = sign(
            &credentials,
            root.did(),
            [8; 32],
            [9; 32],
            None,
            action.clone(),
        )
        .unwrap();
        let args = encode(
            Verb::Publish,
            json!({"statement":hex::encode(first.encode().unwrap()),"audience":1}),
        );
        let Value::Bytes(bytes) = &args[&1] else {
            panic!()
        };
        let decoded = SignedStatement::decode(bytes).unwrap();
        verify_statement(&decoded, None, root.did(), now()).unwrap();
        let Statement::Publication(p) = decoded.statement else {
            panic!()
        };
        assert_eq!(p.action, action);
        assert_eq!(p.number, 1);
        let mut previous = first;
        for control in [
            Action::Retract {
                target: 1,
                reason: "bad".into(),
                issued_at_ms: 0,
            },
            Action::Deprecate {
                note: "move".into(),
                replacement: None,
            },
            Action::HandOver {
                successor: MlDsa65Did::from_digest([3; 32]),
            },
        ] {
            let signed = sign(
                &credentials,
                root.did(),
                [8; 32],
                [9; 32],
                Some(&previous),
                control,
            )
            .unwrap();
            verify_statement(&signed, Some(&previous), root.did(), now()).unwrap();
            previous = signed;
        }
        credentials.chain = vec![agent];
        assert!(sign(&credentials, root.did(), [8; 32], [9; 32], None, action).is_err());
    }

    const SOURCE: Id = [2; 32];
    const LINEAGE: Id = [3; 32];

    /// Pages of a signed chain in the form that the directory returns.
    fn pages(key: &SigningKey, actions: Vec<Action>, size: usize) -> Vec<Json> {
        let mut previous = None;
        let mut number = 0;
        let count = actions.len().div_ceil(size);
        let mut pages: Vec<_> = (1..=count)
            .map(|n| {
                let more = if n < count { "01" } else { "00" };
                json!({"status":"first","identifiers":more,"rows":[],"edits":[]})
            })
            .collect();
        for (index, action) in actions.into_iter().enumerate() {
            number += u64::from(matches!(action, Action::Release { .. }));
            let signed = Statement::Publication(PublicationStatement {
                publisher: key.did().clone(),
                source_space: MlDsa65Did::from_digest(SOURCE),
                lineage: LINEAGE,
                number,
                previous,
                chain: vec![],
                action,
            })
            .sign(key)
            .unwrap();
            previous = Some(signed.digest().unwrap());
            let address = format!(
                "cf://example.com/{}/cfrow1:{}",
                MlDsa65Did::from_digest(SOURCE),
                hex::encode([index as u8 + 1; 32])
            );
            let page = &mut pages[index / size];
            page["rows"].as_array_mut().unwrap().push(json!(address));
            page["edits"].as_array_mut().unwrap().push(json!({
                "op":"update","address":address,
                "fields":{"1":hex::encode(signed.encode().unwrap()),"2":index + 1}
            }));
        }
        pages
    }

    fn released(revision: u64, base: u64) -> Action {
        Action::Release {
            plan: [4; 32],
            subplans: vec![],
            lock: [5; 32],
            bundle: None,
            revision,
            base,
            issued_at_ms: revision,
        }
    }

    fn retracted(target: u64) -> Action {
        Action::Retract {
            target,
            reason: "withdrawn".into(),
            issued_at_ms: 9,
        }
    }

    /// The result, with the cursor of each page that was read.
    async fn history(pages: Vec<Json>) -> (Result<Json>, Vec<Option<Id>>) {
        let mut cursors = Vec::new();
        let mut pages = pages.into_iter();
        let result = verify_history(None, SOURCE, LINEAGE, async |after| {
            cursors.push(after);
            Ok(pages.next().ok_or("Unexpected extra read")?)
        })
        .await;
        (result, cursors)
    }

    /// Reads pages with `page` until the search for `[wanted; 32]` ends.
    fn run(wanted: u8, mut page: impl FnMut(Option<Id>) -> Result<Json>) -> Result<Option<Json>> {
        let mut search = Search::new("instances", [wanted; 32], |_: &Json| true);
        loop {
            let read = page(search.after());
            if let ControlFlow::Break(found) = search.take(read)? {
                return Ok(found);
            }
        }
    }

    /// Reads the row of the lineage `[wanted; 32]` from a list with the rows
    /// 1 to 6, two on a page. Each row has the lineage with its own number.
    /// The rows `gone` leave after the second page. Returns the cursors too.
    fn search(wanted: u8, gone: &[u8]) -> (Result<Option<Json>>, Vec<u8>) {
        let mut rows: Vec<u8> = (1..=6).collect();
        let mut cursors = vec![];
        let found = run(wanted, |after| {
            if cursors.len() == 2 {
                rows.retain(|row| !gone.contains(row));
            }
            let row = after.map_or(0, |id| id[0]);
            cursors.push(row);
            let start = match rows.iter().position(|&n| n == row) {
                Some(at) => at + 1,
                None if row == 0 => 0,
                None => return Err(Failure(json!({"status":"not-found"})).into()),
            };
            let page = rows[start..].iter().take(2).enumerate();
            let edits = page.flat_map(|(at, &n)| {
                let space = MlDsa65Did::from_digest(SOURCE);
                let address = format!("cf://example.com/{space}/cfrow1:{}", hex::encode([n; 32]));
                [
                    json!({"op":"place","at":at,"address":address}),
                    json!({"op":"update","address":address,"fields":{"2":hex::encode([n; 32])}}),
                ]
            });
            Ok(json!({"edits":edits.collect::<Vec<_>>(),"more":start + 2 < rows.len()}))
        });
        (found, cursors)
    }

    #[test]
    fn a_search_goes_on_after_the_last_row_of_a_page_was_removed() {
        for (wanted, gone, cursors) in [
            (6, &[][..], &[0, 2, 4][..]),
            (6, &[4], &[0, 2, 4, 3]),
            // It goes back by one row, then by two, and then to the start.
            (6, &[1, 2, 3, 4], &[0, 2, 4, 3, 1, 0]),
        ] {
            let (found, read) = search(wanted, gone);
            assert!(found.unwrap().is_some(), "{gone:?}");
            assert_eq!(read, cursors, "{gone:?}");
        }
        assert!(search(9, &[4]).0.unwrap().is_none());
    }

    #[test]
    fn a_search_ends_if_the_pages_make_no_progress() {
        let space = MlDsa65Did::from_digest(SOURCE);
        let page = |entity: String| {
            let address = format!("cf://example.com/{space}{entity}");
            json!({"edits":[{"op":"place","at":0,"address":address}],"more":true})
        };
        let row = page(format!("/cfrow1:{}", hex::encode([1; 32])));

        // The page after the only row is refused each time.
        let mut reads = 0;
        let refused = run(9, |after| {
            reads += 1;
            match after {
                None => Ok(row.clone()),
                Some(_) => Err(Failure(json!({"status":"not-found"})).into()),
            }
        });
        assert!(not_found(&*refused.unwrap_err()));
        assert!(reads < 200, "{reads}");

        for (page, expected) in [
            (row, "Repeated catalog cursor"),
            (page(String::new()), "Invalid row address"),
        ] {
            let found = run(9, |_| Ok(page.clone()));
            assert_eq!(found.unwrap_err().to_string(), expected);
        }
    }

    #[tokio::test]
    async fn a_new_installation_gets_the_newest_release_that_stands_alone_and_is_not_retracted() {
        let key = SigningKey::from_seed(&[7; 32]);
        let all = vec![
            released(1, 0),
            released(2, 0),
            released(3, 0),
            released(4, 3),
            retracted(3),
        ];
        let (result, cursors) = history(pages(&key, all, 2)).await;
        assert_eq!(
            result.unwrap(),
            json!({"publisher":key.did().as_str(),"number":2})
        );
        assert_eq!(cursors, [None, Some([2; 32]), Some([4; 32])]);

        let (result, _) = history(pages(&key, vec![released(1, 0), retracted(1)], 2)).await;
        assert_eq!(result.unwrap()["number"], Json::Null);
    }

    #[tokio::test]
    async fn another_publishers_release_is_not_offered_after_a_hand_over() {
        let key = SigningKey::from_seed(&[7; 32]);
        let next = SigningKey::from_seed(&[8; 32]).did().clone();
        let all = vec![
            released(1, 0),
            Action::HandOver {
                successor: next.clone(),
            },
        ];
        let (result, _) = history(pages(&key, all, 2)).await;
        assert_eq!(
            result.unwrap(),
            json!({"publisher":next.as_str(),"number":null})
        );
    }

    #[tokio::test]
    async fn an_incomplete_or_altered_history_is_refused() {
        let key = SigningKey::from_seed(&[7; 32]);
        let good = pages(&key, vec![released(1, 0), released(2, 0), retracted(2)], 2);
        assert_eq!(history(good.clone()).await.0.unwrap()["number"], 1);

        let mut altered = good.clone();
        let statement = altered[1]["edits"][0]["fields"]["1"].as_str().unwrap();
        let mut bytes = hex::decode(statement).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        altered[1]["edits"][0]["fields"]["1"] = json!(hex::encode(bytes));
        let empty = json!({"status":"first","identifiers":"00","rows":[],"edits":[]});
        let mut unmatched = good.clone();
        unmatched[1]["edits"] = json!([]);
        for (reason, pages) in [
            ("an altered signature", altered),
            ("an empty last page", vec![good[0].clone(), empty.clone()]),
            ("a repeated page", vec![good[0].clone(), good[0].clone()]),
            ("a missing first page", vec![good[1].clone()]),
            ("a row without its statement", unmatched),
        ] {
            assert!(history(pages).await.0.is_err(), "{reason} was accepted");
        }
        let error = history(vec![empty]).await.0.unwrap_err();
        assert_eq!(
            error.downcast_ref::<Failure>().unwrap().0["status"],
            "not-found"
        );
    }
}
