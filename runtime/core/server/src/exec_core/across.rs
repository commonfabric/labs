//! Builds one grant-checked, projected first frame at a source's durable head.

use super::*;
use crate::{auth::decode_hex, config::ExportConfig, directory::SpaceId};
use commonfabric_core_exec::{
    World,
    across::{Export, Viewer},
    instances::{Field, Shape},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::{schema::key::Kind, two_commit::Space};

#[derive(Clone, Copy)]
pub(crate) struct Source {
    pub consumer: SpaceId,
    resource: [u8; 32],
    grant: [u8; 32],
    view: ViewId,
    index: SearchIndexId,
}

impl Source {
    pub fn new(binding: ExportConfig) -> HostResult<Self> {
        Ok(Self {
            consumer: decode_hex(&binding.consumer).ok_or("Invalid consumer")?,
            resource: decode_hex(&binding.resource).ok_or("Invalid resource")?,
            grant: decode_hex(&binding.grant).ok_or("Invalid grant")?,
            view: ViewId(binding.view),
            index: SearchIndexId(binding.index),
        })
    }

    /// The operator fixes the export, resource and grant. Only the authenticated
    /// session supplies the viewer for the read and the delivery check.
    pub fn first(
        &self,
        space: &Space,
        assets: &PlanAssets,
        actor: ActingSession,
        session: BrowserSession,
        request: SubscribeMessage,
    ) -> HostResult<FirstMessage> {
        let id = Id::from_bytes(request.instance.as_slice().try_into()?);
        let row = space
            .store()
            .reader()?
            .read(|s| s.instance(id))?
            .filter(|row| row.owner.is_none())
            .ok_or("Unknown export instance")?;
        let hash = row.plan;
        let verified = assets
            .root(hash)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let plan = verified.executable();
        if plan.header.lineage != row.lineage
            || space.store().configured_instance(row.lineage)? != id
        {
            return Err("Unknown export instance".into());
        }
        if request.view != self.view.0
            || !request.parameters.is_empty()
            || !request.window.cursor.is_empty()
        {
            return Err("Expected an unparameterized export".into());
        }
        let output = plan
            .interface
            .outputs
            .get(&self.view)
            .ok_or("Missing export")?;
        let view = &plan.views[&self.view];
        let relation = match view.kept {
            Some(r) => r,
            None => match plan.queries[&view.query].nodes.as_slice() {
                [
                    QueryNode {
                        operator: Operator::Scan { relation },
                        ..
                    },
                ] => *relation,
                _ => return Err("Expected an indexed export".into()),
            },
        };
        let columns = checked(client::storage_columns(plan, relation))?;
        let mut shape = Shape::default();
        for f in output.fields.values() {
            let kind = match columns.fields.get(&f.field.0).ok_or("Unknown column")? {
                image::FieldKind::Value(kind) => *kind,
                _ => Kind::Ref,
            };
            shape.fields.insert(
                f.field,
                Field {
                    kind,
                    name: Some(f.name.clone()),
                    optional: f.ty.optional
                        || matches!(plan.types[f.ty.ty.0 as usize], TypeDef::Optional { .. }),
                },
            );
        }
        let binding = checked(
            Export {
                space: space.id(),
                resource: self.resource,
                plan: &verified,
                view: self.view,
                index: self.index,
                parameters: vec![],
            }
            .bind(&shape),
        )?;
        let identity = space.store().space_identity()?;
        let policy = BrowserPolicy {
            instance: *id.as_bytes(),
            partition: partition(actor.principal),
            position: LabelStore::open(space.store())?.position(),
            time: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs(),
            ..Default::default()
        };
        let mut dictionary = LabelDictionary::new();
        dictionary.advance_positions(policy.position)?;
        let viewer = Viewer {
            user: &session.principal,
            grant: self.grant,
            now: policy.time,
            facts: &[],
            required: &BTreeMap::new(),
        };
        let mut read = binding
            .read(
                Some(space),
                space.durable(),
                &viewer,
                &BTreeMap::new(),
                &mut dictionary,
            )
            .map_err(|_| "Export read refused")?;
        read.output.rows.truncate(request.window.count as usize);
        let (reader, display) = checked(policy.session(&session, 0, &dictionary))?;
        let world = World::default();
        let inputs = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(&verified, &world, &reader, &identity, &inputs, &authority);
        let projection = checked(views::pack(
            &evaluator,
            &display,
            self.view,
            &read.output,
            &mut dictionary,
        ))?;
        let plans = assets.delivery([hash], &request.held_plan_hashes)?;
        let first = client::First {
            policy: policy.clone(),
            session: session.clone(),
            sequence: 1,
            request_id: request.request_id,
            subscription: BrowserSubscription {
                id: request.sub_id,
                space: request.space,
                instance: request.instance,
                plan: hash,
                view: self.view,
                params: vec![],
                window: window(&request.window)?,
            },
            space_position: space.durable().space_position,
            user_position: None,
            rows: vec![],
            plans,
        };
        let release = Release {
            plan: &verified,
            session: &session,
            policy: &policy,
        };
        let delivery = checked(release.first_views(
            &first,
            &[],
            &[],
            request.include_changes,
            [((self.view, 0), projection)].into(),
        ))?;
        let bytes =
            commonfabric_core_abi::encode_first(&delivery).ok_or("Invalid snapshot delivery")?;
        let ServerMessage::First(first) = ServerMessage::decode(&bytes)? else {
            return Err("Expected first".into());
        };
        Ok(first)
    }
}
