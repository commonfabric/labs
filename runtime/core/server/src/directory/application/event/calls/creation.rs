//! SPACE-4. Allocate a root during the caller's event. Only its commit
//! releases the signed genesis, ahead of any calls on the root.
use super::*;
use crate::directory::application::{compose::Program, inputs};
use commonfabric_core_abi::space::{Create, CreateResult, Genesis};
use commonfabric_core_identity::SigningKey;

/// The two evaluations of one event must allocate the same addresses. Only
/// the signed statement survives allocation, including during a full read.
#[derive(Clone, Default)]
pub(in crate::directory::application) struct NewSpaces {
    allocations: std::rc::Rc<std::cell::RefCell<Allocations>>,
}

#[derive(Default)]
struct Allocations {
    handles: BTreeMap<Id, Id>,
    requests: BTreeMap<Id, (ExternalInstance, Vec<u8>)>,
}

impl NewSpaces {
    fn allocate(&self, root: Id, owner: SpaceId, lineage: LineageId, time: i64) -> Option<Id> {
        let mut spaces = self.allocations.borrow_mut();
        if let Some(handle) = spaces.handles.get(&root) {
            return Some(*handle);
        }
        let key = SigningKey::generate().ok()?;
        let space = key.did().digest();
        let mut genesis = Genesis {
            space_id: space,
            first_owner: owner,
            root: Some(lineage),
            created_at_ms: time.try_into().ok()?,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).ok()?;
        let address = ExternalInstance {
            space,
            instance: root,
        };
        let handle = address.handle();
        let request = Create {
            request_id: 1,
            genesis,
        }
        .encode()?;
        spaces.handles.insert(root, handle);
        spaces.requests.insert(handle, (address, request));
        Some(handle)
    }

    pub(in crate::directory::application::event) fn address(
        &self,
        handle: Id,
    ) -> Option<ExternalInstance> {
        self.allocations
            .borrow()
            .requests
            .get(&handle)
            .map(|(address, _)| *address)
    }
}

/// The executable and its transitive imports travel without the caller's
/// source bundle. The caller's turn supplies them before the new space opens.
pub(super) struct Root {
    program: Program,
    lock: Vec<u8>,
    imports: Vec<([u8; 32], Vec<u8>)>,
}

impl Root {
    pub(super) fn load(live: &Live, caller: PlanHash, program: Program) -> HostResult<Self> {
        let lock = live
            .core
            .plan_lock(caller)?
            .ok_or("Missing lock for new space")?;
        let mut imports = vec![];
        let mut seen = BTreeSet::new();
        let mut pending = vec![program.clone()];
        while let Some(part) = pending.pop() {
            for hash in binding::linked_plans(&part.declaration().plan.sub_plans) {
                if seen.insert(hash) {
                    let child = part.with(hash).ok_or("Missing linked declaration")?;
                    let bytes = live
                        .core
                        .executable_bytes(hash)?
                        .ok_or("Missing root dependency")?;
                    imports.push((hash.0, bytes));
                    pending.push(child);
                }
            }
        }
        Ok(Self {
            program,
            lock,
            imports,
        })
    }

    fn install(
        self,
        live: &mut Live,
        session: commonfabric_core_exec::space_instance::Session,
        id: Id,
        event: &[u8; 32],
        label: Label,
    ) -> Result<(), AdminError> {
        let actor = session.principal;
        let plan = self.program.declaration().plan;
        let now_ms = now() as i64;
        live.core
            .install_root_plan(actor, &plan, &self.lock, &self.imports, now_ms)?;
        let mut inputs = inputs::Inputs::new(&plan, Some(&self.lock))?;
        inputs.floor = Some(label.clone());
        let existence = live.core.admin_class(label)?;
        let creation = commonfabric_core_exec::space_instance::Creation {
            session,
            lineage: plan.header.lineage,
            bindings: &inputs.bindings,
            is_root: true,
            now_ms,
            operation: Some((event, live.position + 1)),
        };
        live.core.instantiate_space_root(
            creation,
            id,
            &inputs.derived,
            existence,
            |store, instance| inputs.prepare(store, instance, &plan, actor).map(Some),
        )?;
        live.position += 1;
        Ok(())
    }
}

impl Delivery {
    /// A creation runs under the destination turn, before it has a live space.
    pub(in crate::directory) fn create(
        &mut self,
        directory: &Shared,
        turn: &mut crate::directory::create::Turn,
    ) -> HostResult<Option<Delivered>> {
        let Some(create) = &self.call.creation else {
            return Ok(None);
        };
        let actor = self.principal();
        let request = Create::decode(&create.request).ok_or("Invalid queued genesis")?;
        if request.genesis.space_id != turn.id || request.genesis.first_owner != actor.0 {
            return Err("Misdirected genesis".into());
        }
        if self.call.depth >= commonfabric_core_exec::firing::HOP_LIMIT {
            return Ok(Some(Delivered::refused(ReasonClass::Budget)));
        }
        if turn.slot.live.is_none() && self.expired() {
            return Ok(Some(Delivered::refused(ReasonClass::Expired)));
        }
        let maker = self.maker();
        let session = self.session(maker.as_ref());
        if self.call.scope.needs_session() && session.is_none() {
            return Ok(Some(Delivered::refused(ReasonClass::Unavailable)));
        }
        if let Some(peer) = session {
            if peer.verified.undecided(now())
                && let Some(limits) = peer.verified.limits()
            {
                return Ok(Some(Delivered::Undecided(limits.clone())));
            }
            if !peer.active() {
                return Ok(Some(Delivered::refused(ReasonClass::ENDED)));
            }
            if !peer.verified.permits_creation() {
                return Ok(Some(Delivered::refused(ReasonClass::SCOPE)));
            }
        }
        let Some(root) = self.root.take() else {
            return Ok(Some(Delivered::Answered(Answer::unchanged(
                Disposition::PlanChanged,
            ))));
        };
        let session = commonfabric_core_exec::space_instance::Session {
            principal: actor,
            session_signing_key: match self.call.session_key.as_deref() {
                Some(key) => crate::auth::parse_did(key)
                    .ok_or("Invalid session key")?
                    .digest(),
                None => self.call.delegate.unwrap_or(actor).0,
            },
            acts_for: self.call.provenance.is_some(),
        };
        let install: crate::directory::create::InstallRoot<'_> = Box::new(|live| {
            root.install(
                live,
                session,
                Id::from_bytes(self.call.instance),
                &self.key,
                self.call.label.clone(),
            )
        });
        let result =
            directory.create_prepared(actor, &request.genesis, turn, vec![], Some(install));
        let result = match result {
            Err(error) => match error.downcast_ref::<AdminError>() {
                Some(AdminError::Refused(reason)) => return Ok(Some(Delivered::refused(*reason))),
                Some(AdminError::Denied(reason)) => {
                    return Ok(Some(Delivered::Answered(Answer::unchanged(
                        Disposition::Refused {
                            reason: reason.clone(),
                        },
                    ))));
                }
                _ => return Err(error),
            },
            Ok(result) => result,
        };
        match result {
            CreateResult::Created { .. } => {
                turn.finish_permit()?;
                let _ = directory.arrived.send(turn.id);
                Ok(Some(Delivered::Answered(Answer {
                    refusal: None,
                    unknown: false,
                    observation: None,
                })))
            }
            CreateResult::Refused => Ok(Some(Delivered::refused(ReasonClass::Budget))),
            CreateResult::Busy { .. } => Err("Space creation is busy".into()),
            CreateResult::Unknown(_) => Err("Invalid result of space creation".into()),
        }
    }
}

impl Execution<'_> {
    /// Registers the root for later calls in this event and returns its genesis.
    pub(in crate::directory::application::event) fn create_space(
        &self,
        installed: &InstancePlan,
        site: SubPlanUseId,
        handle: Id,
        label: Label,
        external: &mut BTreeMap<Id, ExternalInstance>,
    ) -> Result<Outgoing, ReasonClass> {
        let SubPlanTarget::Plan { hash } = installed.plan.sub_plans[&site].target else {
            return Err(ReasonClass::Invalid);
        };
        let spaces = self.fresh.allocations.borrow();
        let (to, request) = spaces
            .requests
            .get(&handle)
            .cloned()
            .ok_or(ReasonClass::Invalid)?;
        // Delivery waits for placement. Check that the directory can take
        // this address before committing a call that would have no host.
        self.live
            .and_then(|live| live.application.directory.upgrade())
            .ok_or(ReasonClass::Unavailable)?
            .hosts(to.space, true)?;
        external.insert(handle, to);
        Ok(Outgoing {
            plan: installed.hash,
            to,
            creation: Some(Creation {
                request,
                root: hash.0,
            }),
            interface: InterfaceId(0),
            verb: VerbId(0),
            fields: BTreeMap::new(),
            label,
        })
    }

    /// The runtime asks for an address only when the handler reaches the
    /// creation site. The genesis names the child pattern's lineage.
    pub(super) fn prepare_spaces(
        &self,
        plan: &ExecutablePlan,
        sites: &PlanKeys<SubPlanUseId>,
        world: &mut World,
        labels: &mut LabelDictionary,
        event: &QueuedEvent,
    ) -> Result<(), Unprepared> {
        let mut roots = BTreeMap::new();
        for &site in sites {
            let part = &plan.sub_plans[&site];
            if part.mode == SubPlanMode::NewSpace
                && let SubPlanTarget::Plan { hash } = part.target
            {
                let live = self.live.ok_or(ReasonClass::Unavailable)?;
                let lineage = live
                    .core
                    .plan(hash)
                    .map_err(|_| ReasonClass::Unavailable)?
                    .header
                    .lineage;
                roots.insert(site, lineage);
            }
        }
        if !roots.is_empty() {
            let fresh = self.fresh.clone();
            let owner = event.principal;
            // Only the first owner receives the new space. The root
            // keeps the creation label. A write of the reference still
            // has to fit the destination where the handler stores it.
            let ceiling = labels
                .intern(crate::exec_core::private(&did(&owner)))
                .map_err(Unprepared::fault)?;
            for &site in roots.keys() {
                world
                    .destinations
                    .get_mut(&Destination::Instance(site))
                    .ok_or(ReasonClass::Invalid)?
                    .ceiling = ceiling.clone();
            }
            let time = event.admitted_at_ms;
            world.new_space = Some(std::rc::Rc::new(move |site, root| {
                fresh.allocate(root, owner, *roots.get(&site)?, time)
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
