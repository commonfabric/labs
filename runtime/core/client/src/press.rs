//! A reviewed action pressed from a control that the host draws itself.
use crate::{
    Address, Client, Entity, Id, Json, LabeledOutcome, Read, Result, at, json, now, read::Storage,
    render_review::evidence_for, usage, values,
};
use commonfabric_core_abi::ReviewTerms;
use commonfabric_core_ir::{
    identity::{Cause, Partition, SpaceIdentity, mint},
    plan::{
        Constant, EventArgument, EventBindingTarget, Literal, PlanHash, Scope, SiteId, VerbId,
        ViewId, decode_executable, template_hash,
    },
};
use commonfabric_core_protocol::{
    argument::{Argument, encode_session_values},
    interaction::Authority,
    payload::{Edit, decode_projection},
    protocol::{ClientMessage, ServerMessage},
    wire::Reader,
};
use std::collections::BTreeMap;

impl Client {
    /// Presses a reviewed action of the pattern from a control that the host
    /// draws itself, in place of the control its verified template declares
    /// (CLIENT-65). `address` names the exported verb the control calls,
    /// `action` the control's `data-ui-action`, `args` the constants the
    /// control passes, and `session` the session fields its handler reads,
    /// by their names in the pattern's lock. The host shows the person every
    /// value the control discloses before it calls this.
    pub async fn press(
        &mut self,
        address: &Address,
        action: &str,
        args: Json,
        session: &Json,
        id: Id,
    ) -> Result<LabeledOutcome> {
        let t = self.target(address, true).await?;
        if self.branch.is_some() {
            return Err(usage("Reviewed actions require the main space").into());
        }
        let instance = at(&t.address, Entity::Row(t.instance), vec![])?;
        let hash = t.description.plan_hash;
        let view = t
            .description
            .exports
            .iter()
            .find(|e| e.name == "[UI]")
            .ok_or("The pattern draws no surface")?
            .id;
        // The delivery the press names: the server holds it for this
        // session while the subscription stands.
        let (sub, _mounted, first) = self
            .start_read(
                &instance,
                t.instance,
                view,
                &Read::default(),
                false,
                &Storage::surface(),
            )
            .await?;
        let (ServerMessage::First(first), _) = ServerMessage::decode_positioned(&first)? else {
            return Err("Expected the surface's first delivery".into());
        };
        let mut plans = Reader::payload(&first.dictionaries.plans);
        let delivered = (|| {
            for _ in 0..plans.u32()? {
                let delivered = PlanHash(plans.fixed()?);
                let length = plans.u32()? as usize;
                let bytes = plans.take(length)?;
                if delivered == hash {
                    return Ok(Some(bytes));
                }
            }
            Ok::<_, commonfabric_core_protocol::Error>(None)
        })();
        let plan = delivered
            .ok()
            .flatten()
            .and_then(|bytes| decode_executable(bytes).ok());
        let plan = plan.ok_or("The delivery carries no plan")?;
        let handler = plan
            .interface
            .verbs
            .get(&VerbId(t.export.id))
            .ok_or("Unknown verb")?
            .handler;
        let (mut event, instances) =
            values::event(self, &t.address, t.instance, hash, &t.export, id, &args).await?;
        let named = |field: u32| match &t.export.event {
            Some(commonfabric_core_protocol::describe::Type::Record(fields)) => fields
                .iter()
                .find(|f| f.id == field)
                .map(|f| &args[&f.name]),
            _ => None,
        };
        // The control that declares the action and passes these constants.
        let (template, node, site) = plan
            .templates
            .values()
            .flat_map(|template| {
                template
                    .reviewed_sites()
                    .into_iter()
                    .map(move |(node, site)| (template, node, site))
            })
            .find(|(_, _, site)| {
                matches!(site.event.target, EventBindingTarget::Reviewed { handler: h, .. } if h == handler)
                    && site.contract(&plan.constants).is_some_and(|c| c.action == action)
                    && site.event.arguments.iter().all(|(field, argument)| {
                        let EventArgument::Constant { value } = argument else {
                            return false;
                        };
                        match (&plan.constants[value.0 as usize], named(field.0)) {
                            (
                                Constant::Value {
                                    value: Literal::Bool { value },
                                    ..
                                },
                                Some(Json::Bool(given)),
                            ) => value == given,
                            _ => false,
                        }
                    })
            })
            .ok_or("No control performs the action")?;
        let EventBindingTarget::Reviewed { discloses, .. } = &site.event.target else {
            unreachable!()
        };
        // What the control discloses, with the labels the delivery gave.
        let changes = decode_projection(&first.rows, false).ok_or("Invalid view projection")?;
        let window = changes
            .get(&(ViewId(template.view.0), 0))
            .ok_or("The delivery carries no surface")?;
        let existence = window
            .iter()
            .find_map(|edit| match edit {
                Edit::Existence(label) => Some(label),
                _ => None,
            })
            .ok_or("The surface has no label")?;
        let mut rows = window.iter().filter_map(|edit| match edit {
            Edit::Update {
                support: None,
                id,
                label: Some(label),
                fields,
            } => Some((id, label, fields)),
            _ => None,
        });
        let (Some((row, label, fields)), None) = (rows.next(), rows.next()) else {
            return Err("Expected one row of the surface".into());
        };
        let mut disclosed = BTreeMap::new();
        for hole in discloses.iter() {
            let column = template.holes.get(hole).ok_or("Unknown hole")?.field.0;
            let field = fields
                .get(&column)
                .and_then(|f| f.as_ref())
                .ok_or("A disclosed value is not shown")?;
            let value = field
                .value
                .as_ref()
                .ok_or("A disclosed value is not shown")?;
            let value = values::output(value, &instance)?;
            let value = value
                .as_str()
                .ok_or("A disclosed value is not text")?
                .to_owned();
            let labels = [existence, label].into_iter().chain(&field.labels).cloned();
            disclosed.insert(hole.0.to_string(), (value, column, labels.collect()));
        }
        // The session fields the control's handler reads, each in this
        // reader's session row of its relation: the value the host names, or
        // the field's initial value. The server refuses a run that reads a
        // session field its event did not carry.
        let lock = self.source(&instance, hash.0).await?;
        let lock: Json =
            serde_json::from_str(lock["lock"].as_str().ok_or("The pattern has no lock")?)?;
        let digest = self.principal.digest();
        let partition = u32::from_le_bytes(digest[..4].try_into()?).max(1);
        let partition: Vec<u16> = partition.to_string().encode_utf16().collect();
        let session = session
            .as_object()
            .ok_or_else(|| usage("Expected session fields by name"))?;
        let mut named = 0;
        let mut carried = Vec::new();
        for read in site.event.session_reads.iter() {
            let Some(relation) = plan
                .relations
                .get(&read.relation)
                .filter(|r| r.scope == Scope::PerSession)
            else {
                continue;
            };
            let field = &relation.fields[&read.field];
            let given = lock["fields"][read.relation.0.to_string()]["active"]
                .as_object()
                .and_then(|names| names.iter().find(|(_, id)| **id == json!(read.field.0)))
                .and_then(|(name, _)| session.get(name));
            named += usize::from(given.is_some());
            let initial = field.default.map(|id| &plan.constants[id.0 as usize]);
            let value = match (given, initial) {
                (Some(Json::String(text)), _) => Argument::Text(text.as_str().into()),
                (Some(Json::Null), _) => Argument::Undefined,
                (Some(_), _) => return Err(usage("Expected text session values").into()),
                (
                    None,
                    Some(Constant::Value {
                        value: Literal::String { value },
                        ..
                    }),
                ) => Argument::Text(value.clone()),
                (None, None) if field.ty.optional => Argument::Undefined,
                (None, _) => continue,
            };
            let mut place = [0; 32];
            place[..4].copy_from_slice(&read.relation.0.to_le_bytes());
            let row = mint(
                &SpaceIdentity::new(&t.instance),
                &Cause::State {
                    owner: commonfabric_core_ir::identity::Id::from_bytes(t.instance),
                    site: SiteId(place),
                    partition: Partition::Session(&partition),
                },
            );
            carried.push((
                Argument::Row(read.relation.0, *row.as_bytes()),
                read.field.0,
                value,
            ));
        }
        if named != session.len() {
            return Err(usage("The control reads no such session field").into());
        }
        event.handler = handler.0;
        event.created_at_ms = now() as f64;
        event.session_values = encode_session_values(&carried).ok_or("Invalid session values")?;
        let contract = site
            .contract(&plan.constants)
            .ok_or("The control declares no action")?;
        let terms = ReviewTerms {
            action: contract.action,
            surface: contract.trusted_pattern,
            integrity: contract.required_event_integrity,
            template: template_hash(template).map_err(|_| "Invalid template")?,
            node,
            handler: handler.0,
            view: template.view.0,
            window_id: 0,
            root_view: view,
            row: *row.as_bytes(),
            owner: t.instance,
            space_position: first.positions.space,
            user_position: first.positions.user,
            disclosed,
            inputs: BTreeMap::new(),
        };
        let time = event.created_at_ms as u64;
        let review = evidence_for((t.instance, hash), sub, &terms, first.seq, time)?;
        let authority = Authority::Reviewed(Box::new(review));
        event.evidence = Some(self.sign_invocation(&event, None, authority)?);
        self.submit_labeled(
            id,
            &t.address,
            &t.export.name,
            (args, instances),
            ClientMessage::Event(event).encode_scoped(None)?,
            false,
        )
        .await
    }
}
