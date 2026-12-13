//! Compiled demand uses the subscriber's query context and the installer's
//! durable send authority. The request row owns coalescing across restarts.

use super::{Execution, InstancePlan, Live, Peer, Read, admission};
use crate::{
    HostResult, auth::did, connectors::Registry, directory::CreationPolicy, lifecycle::now,
    protocol::ReasonClass, queue::journal,
};
use commonfabric_core_exec::{
    Datum, Value,
    across::transfer,
    demand::Consumer,
    eval::{Evaluator, constant_datum},
    outbox::{
        DerivedRequestKey, DerivedRequests, OutboxCheck, PayerConfig,
        derived::{Binding, Demand, Site, request_digest},
    },
    space_instance::{PrincipalId, SpaceInstance},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::{
    binding::Store,
    events::{Admission, AdmissionConfig, EventAdmission},
    outbox::Outbox,
};
use std::num::NonZeroU64;

pub(in crate::directory) struct Activation {
    pub(super) id: RuleId,
    pub(super) site: Site,
    installed: InstancePlan,
    parameters: Vec<Literal>,
    installer: PrincipalId,
    binding: Binding,
    time: i64,
}

/// Binds the compiler's linked effect, receiver and relation together.
pub(super) fn resolve(
    installed: &InstancePlan,
    instance: [u8; 32],
    id: RuleId,
    registry: &Registry,
    time: i64,
) -> Option<(Site, PrincipalId, Binding)> {
    let plan = &installed.plan;
    let rule = plan.rules.get(&id)?;
    let effect = EffectId(id.0);
    let def = plan.effects.get(&effect)?;
    let (sink, binding) = registry.binding(installed.hash, effect, &def.sink)?;
    let installer = binding.demand_installer?;
    let verified = commonfabric_core_verify::verify_plan(plan).ok()?;
    let site = Site::from_plan(&verified, instance, id, &binding.name).ok()?;
    if !matches!(rule.principal, RulePrincipal::InstalledBy)
        || !sink.repeatable
        || site.call_site != binding.site
        || plan.relations[&site.relation.relation].scope != Scope::PerSpace
    {
        return None;
    }
    Some((
        site,
        installer,
        Binding {
            sink_id: sink.sink_id,
            parameters: vec![],
            allow_demand: true,
            payer: Some(PayerConfig::Installer(installer)),
            grant: binding.grant,
            expires_at_ms: time.checked_add(binding.lifetime.as_millis().try_into().ok()?)?,
            debounce_ms: 0,
            max_requests: rule.budget.effects,
            charge_per_request: 0,
            charge_limit: 0,
            interval_ms: NonZeroU64::MIN,
        },
    ))
}

impl Read {
    /// An internal request view is available only at a configured demand
    /// site. The compiler projects the caller tuple without reading state.
    pub(super) fn sponsor(
        &self,
        live: &Live,
        installed: &InstancePlan,
        time: i64,
    ) -> Option<(RuleId, Site, PrincipalId, Binding)> {
        let (&id, _) = installed.plan.rules.iter().find(|(_, r)| {
            matches!(r.trigger, RuleTrigger::Demand { view } if view == self.slot)
                && installed.plan.queries[&r.query].inputs.is_empty()
        })?;
        let (site, installer, binding) = resolve(
            installed,
            self.instance(),
            id,
            &live.application.effects,
            time,
        )?;
        live.core
            .role(installer)?
            .can_write()
            .then_some((id, site, installer, binding))
    }

    pub(in crate::directory) fn activation(
        &self,
        live: &Live,
        peer: &Peer,
        parameters: &[u8],
    ) -> Option<Activation> {
        let installed = self.current(live, peer, None)?;
        let time = (now() / 1000 * 1000) as i64;
        let parameters = commonfabric_core_abi::view_parameters(parameters)?;
        let (id, site, installer, binding) = self.sponsor(live, &installed, time)?;
        Some(Activation {
            id,
            site,
            installed,
            parameters,
            installer,
            binding,
            time,
        })
    }
}

impl Activation {
    /// Runs the query as the viewer, then transfers only its public record
    /// into the installer's dictionary for the private dispatch handler.
    pub(super) fn argument(
        &self,
        execution: &Execution,
        peer: &Peer,
        labels: &mut LabelDictionary,
        fuel: &mut u64,
    ) -> Result<Datum, ReasonClass> {
        let verified = commonfabric_core_verify::verify_plan(&self.installed.plan)
            .map_err(|_| ReasonClass::Invalid)?;
        let mut viewer = execution
            .project_for(
                peer.session.principal,
                Some(peer),
                self.site.instance,
                &self.installed,
                false,
            )
            .ok_or(ReasonClass::Policy)?;
        let (session, _) = viewer.policy.session(&viewer.session, 0, &viewer.labels)?;
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &viewer.world,
            &session,
            &execution.application.identity,
            &bindings,
            &authority,
        );
        let rule = &self.installed.plan.rules[&self.id];
        let params = self
            .parameters
            .iter()
            .map(|v| constant_datum(v, &viewer.labels.public()))
            .collect::<Vec<_>>();
        let mut work = Default::default();
        let result = eval.query(rule.query, &params, &mut viewer.labels, *fuel, &mut work)?;
        *fuel = fuel.saturating_sub(work.fuel_used);
        let [row] = result.rows.as_slice() else {
            return Err(ReasonClass::Invalid);
        };
        if result.existence != viewer.labels.public() || row.record.label != viewer.labels.public()
        {
            return Err(ReasonClass::Policy);
        }
        Ok(transfer(&row.record, &viewer.labels, labels)?)
    }

    /// Checks the public request tuple against the bound sink and freshness.
    pub(super) fn payload(
        &self,
        payload: &Datum,
        labels: &LabelDictionary,
    ) -> Result<Vec<u8>, ReasonClass> {
        let Value::Record(fields) = &*payload.value else {
            return Err(ReasonClass::Invalid);
        };
        let field = |i| {
            fields
                .get(&i)
                .map(|d| &*d.value)
                .ok_or(ReasonClass::Invalid)
        };
        let bytes = match field(0)? {
            Value::Text(v) => v.index_key().to_vec(),
            Value::Bytes(v) => v.0.clone(),
            _ => return Err(ReasonClass::Invalid),
        };
        let digest = request_digest(self.binding.sink_id, &[], &bytes);
        let interval = self.site.freshness_interval_ms.map_or(0, NonZeroU64::get);
        if fields.len() != 3
            || payload.label != labels.public()
            || fields.values().any(|v| v.label != labels.public())
            || !matches!(field(1)?, Value::Bytes(v) if v.0 == digest)
            || !matches!(field(2)?, Value::Int(v) if *v >= 0 && *v as u64 == interval)
        {
            return Err(ReasonClass::Policy);
        }
        Ok(bytes)
    }
}

pub(super) fn outbox(store: Store) -> HostResult<Outbox> {
    let (bound, append) = journal(&store)?;
    Ok(Outbox::open(EventAdmission::open(
        store,
        AdmissionConfig::default(),
        bound,
        append,
    )?)?)
}

impl Live {
    pub(in crate::directory) fn activate(
        mut self,
        peer: &Peer,
        sub: u32,
        call: Activation,
        settings: &CreationPolicy,
    ) -> HostResult<Self> {
        let target = call.site.target();
        let time = call.time;
        self = self.with_ingress(settings)?;
        let Some(Admission::New(entry)) =
            self.application
                .admission
                .admit(call.installer, target, None, time, time)?
        else {
            return Err("Missing demand ingress".into());
        };
        let mut seed = [0; 32];
        getrandom::fill(&mut seed)?;
        let queued = entry.queue(call.installed.hash.0, vec![], None, time, seed);
        let prepared = self.execution().run(
            super::event::Input::Demand(peer, &call),
            &call.installed,
            target.instance,
            HandlerId(target.handler),
            &queued,
            &self.application.effects,
        );
        let mut store = self.core.into_store()?;
        let mut changed = false;
        if let Ok((overlay, requests)) = prepared
            && overlay.commit_decision.applied()
            && overlay.upserts.is_empty()
            && overlay.deletes.is_empty()
            && let [request] = requests.as_slice()
            && peer.active()
        {
            let key = DerivedRequestKey {
                instance: target.instance,
                call_site: call.site.call_site,
                digest: request_digest(call.binding.sink_id, &[], &request.payload_bytes),
                label_class: request.request_label,
                freshness_bucket: call
                    .site
                    .freshness_interval_ms
                    .map_or(0, |n| time as u64 / n.get()),
            };
            let row = key.row_id(&self.application.identity);
            if self
                .reader
                .borrow_mut()
                .read(|s| s.get(call.site.relation, &row))?
                .is_none()
            {
                let mut requests = DerivedRequests::new(call.site, call.binding);
                requests.demand(
                    Demand {
                        consumer: Consumer::Subscription {
                            session: u64::from_le_bytes(peer.id[..8].try_into()?),
                            id: sub.into(),
                        },
                        row,
                    },
                    peer.session.principal,
                    request.request_label,
                    request.payload_bytes.clone(),
                    time as u64,
                );
                let mut outbox = outbox(store)?;
                let check = OutboxCheck {
                    sinks: self.application.effects.specs(),
                    subject: did,
                };
                let report = requests.fire(&mut outbox, &check, queued)?;
                self.application.pending |= !report.outbox.is_empty();
                changed = !report.changed.is_empty();
                store = outbox.into_store();
            }
        }
        self.application.admission = admission(&mut store)?;
        self.core = SpaceInstance::open(store, settings.sender_role)?;
        settings.configure(&mut self.core);
        if changed {
            self.publish_response(target.instance)?;
        }
        Ok(self)
    }
}
