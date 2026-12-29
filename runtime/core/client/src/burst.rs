//! First-immediate sender for one pure value-replacement handler.
use crate::{Address, Client, Json, LabeledOutcome, Result, session::Key};
use commonfabric_core_identity::{SigningKey, sha256, space_digest};
use commonfabric_core_protocol::interaction::{
    Body, Id, LiveBurst, Micro, Opening, ReplayBurst, Session, Signed, Target, step_head,
};

struct Active {
    descriptor: LiveBurst,
    bytes: usize,
    argument: Vec<u8>,
    generation: Option<u64>,
}

/// Recovery metadata is local and never changes the signed argument.
pub struct PendingEdit {
    pub invocation: ReplayBurst,
    pub sent_generation: Option<u64>,
}

impl std::ops::Deref for PendingEdit {
    type Target = ReplayBurst;
    fn deref(&self) -> &ReplayBurst {
        &self.invocation
    }
}

#[derive(PartialEq)]
struct Owner {
    deployment: crate::Id,
    principal: crate::Id,
    signer: crate::Id,
}

impl From<&Client> for Owner {
    fn from(client: &Client) -> Self {
        Self {
            deployment: client.deployment.digest(),
            principal: client.principal.digest(),
            signer: client.credentials.signer.did().digest(),
        }
    }
}

/// Keeps each rotated invocation until a durable response settles its retry key.
pub struct Setter {
    binding: Session,
    owner: Option<Owner>,
    space: Vec<u8>,
    target: Target,
    plan_hash: [u8; 32],
    last: Option<u64>,
    current: Option<Active>,
    pending: Vec<PendingEdit>,
    generation: Option<u64>,
}

impl Setter {
    pub fn new(
        binding: Session,
        space: &commonfabric_core_identity::PublicKey,
        target: Target,
        plan_hash: [u8; 32],
    ) -> Result<Self> {
        if binding.welcome.is_none() {
            return Err("Missing burst limits".into());
        }
        Ok(Self {
            binding,
            owner: None,
            space: space.to_vec(),
            target,
            plan_hash,
            last: None,
            current: None,
            pending: vec![],
            generation: None,
        })
    }

    /// Bind reconnects to the deployment, principal and signing key of this lease.
    pub fn for_client(
        client: &Client,
        address: &Address,
        target: Target,
        plan_hash: [u8; 32],
    ) -> Result<Self> {
        client.check_authority(address)?;
        if client.branch.is_some() {
            return Err("Bursts require a main-space session".into());
        }
        let id = crate::space(address)?;
        let space = client.space_key(&id)?.ok_or("Missing space public key")?;
        let mut setter = Self::new(
            client
                .interaction
                .clone()
                .ok_or("Missing signing session")?,
            space.as_slice().try_into()?,
            target,
            plan_hash,
        )?;
        setter.owner = Some(Owner::from(client));
        setter.generation = client.generations.lock().unwrap().get(&id).copied();
        Ok(setter)
    }

    /// Query the oldest edit first. Only an unambiguous miss permits a new signature.
    /// An edit with an unknown answer comes after the others. They still name it,
    /// and the server answers `busy` to an edit until the one it names is settled.
    pub async fn recover_on(
        &mut self,
        client: &mut Client,
        address: &Address,
    ) -> Result<Option<Json>> {
        use commonfabric_core_protocol::protocol::{EventMessage, FrameMessage, Outcome};
        let Some(edit) = self
            .pending
            .iter()
            .find(|edit| client.uncertain(sha256(&edit.burst_id)).is_none())
            .or(self.pending.first())
        else {
            return Ok(None);
        };
        if client.branch.is_some()
            || self.owner != Some(Owner::from(&*client))
            || crate::space(address)?
                != commonfabric_core_identity::did_from_public_key(
                    self.space.as_slice().try_into()?,
                )
                .digest()
        {
            return Err("Burst belongs to a different session scope".into());
        }
        client.check_authority(address)?;
        let binding = client
            .interaction
            .as_ref()
            .ok_or("Missing signing session")?;
        if binding.session_anchor != self.binding.session_anchor {
            if self.current.is_some() {
                return Err("Disconnect the active burst before recovery".into());
            }
            self.binding = binding.clone();
            self.last = None;
        }
        let id = edit.burst_id;
        // CALL-18 separates short retry IDs from literal 32-byte IDs by hashing both fields.
        let target = EventMessage::target_for(
            self.target.instance,
            self.target.handler,
            self.target.owning_row,
        );
        let mut result = client.query(address, sha256(&target), sha256(&id)).await?;
        if result["status"] != "not-recorded" {
            if !matches!(result["status"].as_str(), Some("admitted" | "uncertain")) {
                self.settled(id);
            }
            return Ok(Some(result));
        }
        if crate::journal::uncertain_miss(&result, edit.sent_generation, edit.created_at_ms as f64)?
            || crate::now().saturating_sub(edit.created_at_ms) >= client.retry_window_ms
        {
            result["status"] = "unknowable".into();
            return Ok(Some(result));
        }
        let instance = crate::at(address, crate::Entity::Row(self.target.instance), vec![])?;
        client.lookup(&instance).await?;
        let invocation = edit.invocation.clone().recover(client.request_id()?.into());
        let bytes = self.sign(&client.credentials.signer, Body::Invoke(invocation))?;
        let reply = client.exchange(Key::Burst(id), bytes).await?;
        let (frame, _) = FrameMessage::decode_batch(&reply)?;
        let item = frame
            .replies
            .iter()
            .find(|m| m.client_event_id == id)
            .ok_or("Missing burst reply")?;
        let result = client
            .concluded(
                sha256(&id),
                LabeledOutcome {
                    json: crate::values::outcome(&item.kind, address)?,
                    ..Default::default()
                },
            )
            .json;
        if matches!(item.kind, Outcome::Receipt(_)) {
            self.settled(id);
        }
        Ok(Some(result))
    }

    /// Sets the generation of the baseline used for subsequent edits.
    pub fn set_generation(&mut self, generation: u64) {
        self.generation = Some(generation);
    }

    /// Earliest idle or rotation trigger, in the same clock as the input.
    pub fn seal_at(&self) -> Option<u64> {
        let b = &self.current.as_ref()?.descriptor;
        Some(
            self.last?.saturating_add(200).min(
                b.created_at_ms
                    .saturating_add(self.binding.welcome.as_ref()?.seal_age_ms.into()),
            ),
        )
    }

    /// The caller allocates unique slots across this session's targets.
    pub fn edit(
        &mut self,
        key: &SigningKey,
        now: u64,
        id: Id,
        slot: u16,
        sequence: u64,
        argument: Vec<u8>,
    ) -> Result<Vec<Vec<u8>>> {
        if self
            .owner
            .as_ref()
            .is_some_and(|owner| owner.signer != key.did().digest())
        {
            return Err("Unexpected setter signer".into());
        }
        let mut output = vec![];
        let limits = self.binding.welcome.clone().ok_or("Missing burst limits")?;
        let max = limits.max_unsealed_bytes as usize;
        if argument.is_empty() || argument.len() > max {
            return Err("Invalid setter argument".into());
        }
        if self.seal_at().is_some_and(|due| now >= due)
            || self
                .current
                .as_ref()
                .is_some_and(|c| c.bytes + argument.len() > max)
        {
            output.push(self.seal(key, now)?);
        }
        let previous = self.pending.last().map(|b| b.burst_id);
        if self.current.is_none()
            && previous.is_none()
            && self.last.is_none_or(|t| now.saturating_sub(t) >= 200)
        {
            let event = ReplayBurst {
                burst_id: id,
                after_burst_id: None,
                target: self.target.clone(),
                plan_hash: self.plan_hash,
                created_at_ms: now,
                coalesced_argument: argument,
            };
            output.push(self.sign(key, Body::Invoke(event.clone().recover(sequence)))?);
            self.pending.push(PendingEdit {
                invocation: event,
                sent_generation: self.generation,
            });
            self.last = Some(now);
            return Ok(output);
        }
        let mut opening = None;
        let mut descriptor = if let Some(active) = &self.current {
            active.descriptor.clone()
        } else {
            let first = Opening {
                space_digest: space_digest(&self.space),
                plan_hash: self.plan_hash,
                target: self.target.clone(),
                created_at_ms: now,
                burst_id: id,
                after_burst_id: previous,
            };
            let chain_head = first
                .initial_head(self.binding.session_anchor, sha256)
                .map_err(|_| "Invalid burst opening")?;
            opening = Some(first);
            LiveBurst {
                burst_slot: slot,
                burst_id: id,
                after_burst_id: previous,
                plan_hash: self.plan_hash,
                created_at_ms: now,
                to_seq: 0,
                chain_head,
            }
        };
        descriptor.to_seq += 1;
        descriptor.chain_head =
            step_head(descriptor.chain_head, descriptor.to_seq, &argument, sha256);
        let mut frame = Micro {
            session_slot: self.binding.session_slot,
            burst_slot: descriptor.burst_slot,
            burst_seq: descriptor.to_seq.try_into()?,
            opening,
            step_bytes: argument,
            mac: [0; 16],
        };
        frame
            .authenticate(&limits.micro_mac_key)
            .map_err(|_| "Invalid micro")?;
        output.push(frame.encode().map_err(|_| "Invalid micro")?);
        let bytes = self.current.as_ref().map_or(0, |c| c.bytes) + frame.step_bytes.len();
        let rotate = bytes == max || descriptor.to_seq == limits.max_unsealed_frames;
        self.current = Some(Active {
            descriptor,
            bytes,
            argument: frame.step_bytes,
            generation: self
                .current
                .as_ref()
                .map_or(self.generation, |c| c.generation),
        });
        self.last = Some(now);
        if rotate {
            output.push(self.seal(key, now)?);
        }
        Ok(output)
    }

    pub fn seal(&mut self, key: &SigningKey, now: u64) -> Result<Vec<u8>> {
        let active = self.current.as_ref().ok_or("No open burst")?;
        let b = &active.descriptor;
        let bytes = self.sign(
            key,
            Body::Seal {
                burst: b.clone(),
                sealed_at_ms: now,
            },
        )?;
        self.retain_open();
        Ok(bytes)
    }

    /// Retain the final value even if the transport dies before the seal.
    pub fn disconnect(&mut self) {
        self.retain_open();
        self.last = None;
    }

    fn retain_open(&mut self) {
        let Some(active) = self.current.take() else {
            return;
        };
        let b = active.descriptor;
        self.pending.push(PendingEdit {
            sent_generation: active.generation,
            invocation: ReplayBurst {
                burst_id: b.burst_id,
                after_burst_id: b.after_burst_id,
                target: self.target.clone(),
                plan_hash: b.plan_hash,
                created_at_ms: b.created_at_ms,
                coalesced_argument: active.argument,
            },
        });
    }

    /// After CALL-18 permits replay, only the oldest unsettled burst may be sent.
    /// Both a commit and a refusal retire its ordering constraint.
    pub fn replay(
        &self,
        binding: &Session,
        key: &SigningKey,
        sequence: u64,
    ) -> Result<Option<Vec<u8>>> {
        let Some(burst) = self.pending.first() else {
            return Ok(None);
        };
        self.sign_for(
            binding,
            key,
            Body::Invoke(burst.invocation.clone().recover(sequence)),
        )
        .map(Some)
    }

    pub fn pending(&self) -> &[PendingEdit] {
        &self.pending
    }

    pub fn settled(&mut self, id: Id) {
        self.pending.retain(|b| b.burst_id != id);
    }

    fn sign(&self, key: &SigningKey, body: Body) -> Result<Vec<u8>> {
        self.sign_for(&self.binding, key, body)
    }

    fn sign_for(&self, binding: &Session, key: &SigningKey, body: Body) -> Result<Vec<u8>> {
        let space = if matches!(body, Body::Seal { .. }) {
            space_digest(&self.space).to_vec()
        } else {
            self.space.clone()
        };
        let mut message = Signed {
            session_slot: binding.session_slot,
            request_id: 0,
            space,
            body,
            signature: vec![],
        };
        let payload = message
            .payload(binding.session_anchor, Some(&self.target), sha256)
            .map_err(|_| "Invalid burst")?;
        message.signature = key.try_sign_cose(&payload)?.to_vec();
        message.encode().map_err(|_| "Invalid burst".into())
    }
}

/// Trusted surfaces read only confirmed rows. Ordinary windows replay pending
/// operations over the latest cleared remote projection.
pub struct Visible<T> {
    pub confirmed: T,
    pub provisional: Option<(u64, T)>,
}
impl<T> Visible<T> {
    pub fn visible<R>(&self, pending: impl FnOnce(&T) -> R) -> R {
        pending(
            self.provisional
                .as_ref()
                .map_or(&self.confirmed, |(_, rows)| rows),
        )
    }
    pub fn promote(&mut self, revision: u64) -> bool {
        if let Some((_, rows)) = self.provisional.take_if(|(rev, _)| *rev == revision) {
            self.confirmed = rows;
            return true;
        }
        false
    }
}
