//! Dispatch of explicitly registered provider setters.

use super::*;
use commonfabric_core_exec::{eval::composition::direct, runtime::Staged};
use commonfabric_core_kernel::TimedLabel;

/// Supplied by the trusted provider registry. Internal state inputs alone
/// are never evidence that a field is exported for writing.
pub struct WriterGrant {
    pub plan: PlanHash,
    pub instance: Id,
    pub view: ViewId,
    pub input: InputId,
    pub verb: Id,
}

pub struct Setter {
    issuer: BrowserSession,
    revision: u64,
    grant: WriterGrant,
    address: Slot,
}

fn resolve(provider: &Declaration, frame: &Frame, grant: &WriterGrant) -> HostResult<Slot> {
    if provider.plan.hash() != grant.plan
        || frame.hash != grant.plan
        || frame.instance != grant.instance
    {
        return Err("Wrong setter endpoint".into());
    }
    let output = provider
        .plan
        .interface
        .outputs
        .get(&grant.view)
        .ok_or("Missing output")?;
    let field = output
        .fields
        .values()
        .find(|f| f.name.current == output.name.current)
        .ok_or("Missing field")?;
    let scalar = direct(&provider.plan, grant.view, field.field).ok_or("Computed output")?;
    let address = frame
        .world
        .inputs
        .get(&scalar)
        .ok_or("Missing stored value")?;
    if frame.world.inputs.get(&grant.input) != Some(address) {
        return Err("Wrong writer".into());
    }
    let input = provider
        .plan
        .inputs
        .get(&grant.input)
        .ok_or("Unknown writer")?;
    if !matches!(&input.kind,InputKind::Reference{writes,..} if writes.contains(&address.1))
        || !matches!(provider.plan.types[input.ty.0 as usize],TypeDef::Reference{kind:RefKind::Writable{field,row_type}} if field==address.1 && row_type==provider.plan.relations[&address.0.relation].row_type)
        || !matches!(provider.plan.types[field.ty.ty.0 as usize], TypeDef::Bool)
    {
        return Err("Not a writable flag".into());
    }
    Ok(address.clone())
}

impl Frame {
    pub fn setter(
        &mut self,
        reader: &Declaration,
        key: &RowKey,
        via: FieldId,
        provider: &Declaration,
        frame: &Frame,
        grant: WriterGrant,
    ) -> HostResult<Setter> {
        let address = resolve(provider, frame, &grant)?;
        let source = self
            .world
            .rows
            .get(key)
            .and_then(|r| r.fields.get(&via))
            .ok_or("Missing member")?;
        if self.hash != reader.plan.hash()
            || frame.actor != self.actor
            || *source.value != Value::Reference(Reference::Handle(grant.instance))
        {
            return Err("Wrong member or session".into());
        }
        let ty = reader.plan.relations[&key.relation].fields[&via].ty.ty;
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = reader.plan.types[ty.0 as usize]
        else {
            return Err("Expected member".into());
        };
        let output = &provider.plan.interface.outputs[&grant.view];
        let setters = reader
            .plan
            .interface
            .member_setters
            .get(&interface)
            .ok_or("No setter")?;
        let setter = setters
            .values()
            .find(|s| {
                output
                    .name
                    .accepts(&reader.plan.interface.requires[&interface].outputs[&s.field].name)
            })
            .ok_or("Unexported setter")?;
        let capability = Datum::new(
            Value::Reference(Reference::Handle(grant.verb)),
            source.label.clone(),
        );
        let ceiling = frame.world.destinations[&Destination::Field(address.0.relation, address.1)]
            .ceiling
            .clone();
        self.world.destinations.insert(
            Destination::Verb(grant.verb),
            WritePolicy {
                ceiling,
                integrity: None,
            },
        );
        self.world.member_values.insert(
            (grant.instance, interface, Some(setter.field)),
            Datum::new(Value::Some(capability.clone()), source.label.clone()),
        );
        self.world
            .member_writers
            .insert((grant.instance, interface, setter.field), capability);
        Ok(Setter {
            issuer: self.actor.clone(),
            revision: frame.revision,
            grant,
            address,
        })
    }
}

impl Setter {
    /// Requires a fresh provider snapshot and issuer evidence on the precise send.
    pub fn commit(
        self,
        provider: &Declaration,
        state: &mut State,
        frame: Frame,
        entry: &Staged,
        authorize: impl FnOnce(&BrowserSession, &WriterGrant, &Staged) -> HostResult<TimedLabel>,
        context: (&SpaceIdentity, &mut LabelDictionary),
    ) -> HostResult<()> {
        let (identity, labels) = context;
        let Change::SendVerb(verb, event) = &entry.change else {
            return Err("Expected setter delivery".into());
        };
        if frame.actor != self.issuer
            || frame.revision != self.revision
            || state.revision != self.revision
            || state.id != self.grant.instance
            || resolve(provider, &frame, &self.grant)? != self.address
            || entry.destination != Destination::Verb(self.grant.verb)
            || *verb.value != Value::Reference(Reference::Handle(self.grant.verb))
        {
            return Err("Stale setter".into());
        }
        let Value::Record(fields) = &*event.value else {
            return Err("Invalid payload".into());
        };
        let Some(value) = fields.get(&0).filter(|_| fields.len() == 1) else {
            return Err("Invalid payload".into());
        };
        let evidence = authorize(&frame.actor, &self.grant, entry)?;
        let mut label = entry.label.clone();
        for dependency in [&event.label, &value.label, &verb.label, &evidence] {
            label = labels.join_ids(&label, dependency)?;
        }
        let observed = labels.resolve(&label)?;
        let shape = commonfabric_core_kernel::FactoredLabel::new(
            Label {
                confidentiality: observed.confidentiality().to_vec(),
                integrity: labels.resolve(&evidence)?.integrity().to_vec(),
            },
            observed.exchange_units().to_vec(),
        )?;
        let payload = Datum::new((*value.value).clone(), labels.intern(shape)?);
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            &provider.plan,
            &frame.world,
            &frame.session,
            identity,
            &bindings,
            &authority,
        );
        let admitted = checked(evaluator.admit_flag(self.grant.input, payload, labels))?;
        apply_rows(&mut state.base, &[admitted], &[]);
        state.revision += 1;
        Ok(())
    }
}
