//! Materializes a checked window for one authenticated recipient.

use super::{Live, Peer, Projection};
use crate::{
    auth::did,
    describe::Delivery,
    directory::views::{Demand, InstancePlan},
    protocol::{
        Dictionaries, Positions, ReadOptions, ServerMessage, SubscribeMessage, ViewWindow, call,
    },
};
use commonfabric_core_exec::{
    client::{
        self, BrowserSession,
        release::{CheckedFrame, Recipient, Release},
        views,
    },
    eval::{Evaluator, constant_datum},
};
use commonfabric_core_ir::{identity::Id, plan::ViewId};
use std::collections::BTreeMap;

/// The fuel of one read of a view.
const FUEL: u64 = 16_777_216;

pub(crate) struct Read {
    initial: Option<Box<InstancePlan>>,
    delivery: Option<Delivery>,
    pub(super) browser: Option<super::ui::Browser>,
    instance: [u8; 32],
    hash: commonfabric_core_ir::plan::PlanHash,
    pub(super) slot: ViewId,
    recipient: Recipient,
    pub positions: Positions,
    pub(in crate::directory) dependencies: std::collections::BTreeSet<[u8; 32]>,
    /// The bound the last refused release reached, where this session may
    /// be told it.
    pub(in crate::directory) limit: Option<(call::Limit, u64)>,
}

impl Read {
    pub fn new(
        peer: &Peer,
        plan: InstancePlan,
        request: &mut SubscribeMessage,
        options: &ReadOptions,
    ) -> Option<Self> {
        let browser = if peer.engine
            && crate::http::root_view(&plan.plan) == Some(ViewId(request.view))
            && plan
                .plan
                .views
                .get(&ViewId(request.view))?
                .template
                .is_some()
        {
            if options.once
                || options.projection.is_some()
                || !peer.verified.unrestricted()
                || peer.session.acts_for
            {
                return None;
            }
            Some(super::ui::Browser::new(request))
        } else {
            None
        };
        let delivery = if browser.is_some() {
            None
        } else {
            Delivery::new(plan.hash, &plan.plan, request, options)
        };
        // A compiler-generated demand view has no interface export. Only
        // the verified request tuple is eligible for this subscription.
        let instance = request.instance.as_slice().try_into().ok()?;
        let slot = ViewId(request.view);
        if browser.is_none()
            && delivery.is_none()
            && (options.once
                || options.projection.is_some()
                || plan.branch.is_some()
                || crate::describe::view(&plan.plan, request.view).is_some())
        {
            return None;
        }
        Some(Self {
            instance,
            hash: plan.hash,
            initial: Some(Box::new(plan)),
            slot,
            browser,
            delivery,
            recipient: Recipient::new(BrowserSession {
                principal: did(&peer.session.principal.0),
                id: peer.id.to_vec(),
            }),
            positions: Positions::default(),
            dependencies: Default::default(),
            limit: None,
        })
    }

    pub(in crate::directory) fn paint(&mut self) -> Option<Vec<u8>> {
        self.browser.as_mut()?.paint.take()
    }

    pub fn instance(&self) -> [u8; 32] {
        self.instance
    }

    pub fn current(&self, live: &Live, peer: &Peer, branch: Option<u64>) -> Option<InstancePlan> {
        if !peer.read_access(live)?.can_read() {
            return None;
        }
        live.instance_plan(peer, self.instance, branch)
            .filter(|p| p.hash == self.hash)
    }

    pub fn release(
        &mut self,
        live: &Live,
        peer: &Peer,
        demand: &Demand,
        sub: u32,
        tables: &mut Dictionaries,
        delta: bool,
    ) -> Option<Vec<u8>> {
        // The first release shares the subscription's authenticated turn.
        // Every subsequent release reopens the branch under live authority.
        let mut installed = match self.initial.take() {
            Some(plan) => *plan,
            None => self.current(live, peer, demand.branch)?,
        };
        if let Some(browser) = &mut self.browser {
            installed.ui = Some(super::Ui::load(
                live.core.store(),
                &installed.plan,
                self.instance,
            )?);
            browser.attach(
                live,
                peer,
                demand.branch.unwrap_or(0),
                self.instance,
                self.hash,
            );
            let projection = live.projection(peer, self.instance, &installed, true)?;
            self.positions = projection.positions;
            self.dependencies.clone_from(&projection.dependencies);
            let bytes = browser.release(
                live,
                peer,
                demand,
                sub,
                tables,
                &mut self.recipient,
                &installed,
                projection,
                &mut self.dependencies,
                delta,
            )?;
            return Some(bytes);
        }
        if self.delivery.is_none() {
            self.sponsor(live, &installed, crate::lifecycle::now() as i64)?;
        }
        // A linked view needs the verified imports of this exact installation.
        let assets;
        let verified = if installed.branch.is_none() && !installed.plan.sub_plans.is_empty() {
            assets = crate::http::PlanAssets::from_store(live.core.store(), installed.hash).ok()?;
            assets.root(installed.hash)?.installed.verified()
        } else {
            commonfabric_core_verify::verify_plan(&installed.plan).ok()?
        };
        if installed.branch.is_none()
            && live
                .core
                .store()
                .installation(installed.plan.header.lineage)
                .ok()?
                .is_some()
        {
            installed.ui = Some(super::Ui::load(
                live.core.store(),
                &installed.plan,
                self.instance,
            )?);
        }
        let Projection {
            mut policy,
            session,
            world,
            mut labels,
            mut positions,
            dependencies,
            classes,
            ..
        } = live.projection(
            peer,
            self.instance,
            &installed,
            installed.plan.queries[&installed.plan.views[&self.slot].query].row_set_mode
                == commonfabric_core_ir::plan::RowSetMode::Skip,
        )?;
        let (caller, display) = policy.session(&session, 0, &labels).ok()?;
        let query_bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let eval = Evaluator::new(
            &verified,
            &world,
            &caller,
            &live.application.identity,
            &query_bindings,
            &authority,
        );
        let params = commonfabric_core_abi::view_parameters(&demand.parameters)?;
        let args = params
            .iter()
            .map(|v| constant_datum(v, &labels.public()))
            .collect::<Vec<_>>();
        let view = self.slot;
        let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
        self.limit = None;
        let mut output = match eval.read_view(view, &args, None, &mut labels, FUEL, &mut counters) {
            Ok(output) => output,
            Err(refusal) => {
                // Which bound an evaluation reached depends on everything it
                // read (LABEL-34). The session learns it only where it may be
                // shown every row the evaluation was given.
                if refusal == commonfabric_core_exec::Refusal::Limit
                    && world.rows.iter().all(|(_, row)| {
                        row.fields
                            .values()
                            .map(|field| &field.label)
                            .chain([&row.existence])
                            .all(|label| labels.can_access_id(&display, label) == Ok(true))
                    })
                {
                    self.limit = counters.limit;
                }
                return None;
            }
        };
        let ViewWindow { cursor, count } = &demand.window;
        if *count > 65536 {
            return None;
        }
        let mut window = commonfabric_core_exec::subs::ViewWindow {
            after: None,
            count: Some(*count),
        };
        if !cursor.is_empty() {
            let after = Id::from_bytes(cursor.as_slice().try_into().ok()?);
            let at = output.rows.iter().position(|row| row.id == after)?;
            output.rows.drain(..=at);
            window.after = Some(after);
        }
        output.rows.truncate(*count as usize);
        let packed = views::pack(&eval, &display, view, &output, &mut labels).ok()?;
        if !peer.verified.admits_label(&packed.existence)
            || packed.rows.iter().chain(packed.support.values()).any(|r| {
                !peer.verified.admits_label(&r.label)
                    || r.fields
                        .values()
                        .flat_map(|f| &f.labels)
                        .any(|l| !peer.verified.admits_label(l))
            })
        {
            return None;
        }
        let image = views::Image::from([((view, 0), packed)]);
        // This interface releases only the checked view. Its recipient has
        // no local state rows with which to resolve private singleton slots.
        policy.inputs.clear();
        let classes = policy
            .bindings
            .values()
            .copied()
            .filter(|id| *id != 0)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|id| Some((id, super::ui::portable(classes.class_shape(id)?)?)))
            .collect::<Option<Vec<_>>>()?;
        let release = Release {
            plan: &verified,
            session: &session,
            policy: &policy,
        };
        let (mut bytes, next) = if delta {
            let edits = views::diff(self.recipient.views(sub)?, &image);
            let frame = client::Frame {
                sequence: 1,
                plans: vec![],
                settlements: vec![],
                deltas: vec![client::ConfirmedDelta {
                    subscription: sub,
                    request_id: Some(demand.request),
                    window: Some(window),
                    policy: Some(policy.clone()),
                    space_position: positions.space,
                    user_position: positions.user,
                    edits: vec![],
                }],
            };
            let checked = CheckedFrame::check_views(
                &frame,
                &classes,
                &self.recipient,
                &[(sub, release)].into(),
                [(sub, edits)].into(),
            )
            .ok()?;
            let ServerMessage::Frame(mut f) =
                ServerMessage::decode(&commonfabric_core_abi::encode_frame(&checked)?).ok()?
            else {
                return None;
            };
            (f.deltas.pop()?.delta, checked.into_recipient())
        } else {
            let first = client::First {
                sequence: 1,
                request_id: demand.request,
                policy: policy.clone(),
                session: session.clone(),
                subscription: client::BrowserSubscription {
                    id: sub,
                    space: live.core.space_id().to_vec(),
                    instance: self.instance.to_vec(),
                    plan: installed.hash,
                    view,
                    params,
                    window,
                },
                space_position: positions.space,
                user_position: positions.user,
                rows: vec![],
                plans: vec![],
            };
            let checked = release
                .first_views(&first, &[], &classes, false, image)
                .ok()?;
            let ServerMessage::First(f) =
                ServerMessage::decode(&commonfabric_core_abi::encode_first(&checked)?).ok()?
            else {
                return None;
            };
            let mut next = Recipient::new(session.clone());
            next.admit(&checked).ok()?;
            (f.rows, next)
        };
        if let Some(delivery) = &mut self.delivery {
            if delta {
                delivery.count = *count;
            }
            delivery.release(sub, &mut positions, &mut bytes, delta, tables)?;
        } else {
            let (projected, more) = commonfabric_core_abi::describe::project_rows(
                &bytes,
                delta,
                view.0,
                &[0, 1, 2].into(),
                *count,
            )?;
            bytes = projected;
            positions.user = None;
            tables.identifiers.extend(sub.to_le_bytes());
            tables.identifiers.extend(self.instance);
            tables.identifiers.extend(self.hash.0);
            tables.identifiers.extend(view.0.to_le_bytes());
            tables.identifiers.push(more.into());
        }
        self.dependencies = dependencies;
        self.positions = positions;
        self.recipient = next;
        Some(bytes)
    }
}
