//! Supplies strict member inputs to a verified collection query.

use super::*;
use commonfabric_core_exec::{
    Refusal,
    eval::{OutputRow, QueryBindings},
    runtime::QueryOrder,
};
use commonfabric_core_kernel::TimedLabel;

pub struct Collection {
    input: InputId,
    interface: InterfaceId,
    existence: TimedLabel,
    rows: Vec<OutputRow>,
    records: BTreeMap<Id, Datum>,
    deferred: Vec<(TypeId, Datum)>,
}

impl Collection {
    pub fn new(d: &Declaration, input: InputId, existence: TimedLabel) -> HostResult<Self> {
        let ty = d.plan.inputs.get(&input).ok_or("Unknown collection")?.ty;
        let TypeDef::Reference {
            kind: RefKind::Members { interface },
        } = d.plan.types[ty.0 as usize]
        else {
            return Err("Not a member collection".into());
        };
        Ok(Self {
            input,
            interface,
            existence,
            rows: vec![],
            records: Default::default(),
            deferred: vec![],
        })
    }

    pub fn add(
        &mut self,
        reader: &Declaration,
        provider: &Declaration,
        id: Id,
        outputs: Vec<Projection>,
    ) -> HostResult<()> {
        let contract = &reader.plan.interface.requires[&self.interface];
        let mut record = BTreeMap::new();
        for output in outputs {
            if output.instance != id || output.provider != provider.plan.hash() {
                return Err("Wrong member".into());
            }
            let export = &provider.plan.interface.outputs[&output.view];
            let (&key, expected) = contract
                .outputs
                .iter()
                .find(|(_, f)| export.name.accepts(&f.name))
                .ok_or("Unknown member field")?;
            let supplied = export
                .fields
                .values()
                .find(|f| f.name.accepts(&expected.name))
                .ok_or("Missing export")?;
            if !reader
                .plan
                .accepts_export(expected.ty.ty, &provider.plan, supplied.ty.ty)
            {
                return Err("Incompatible member field".into());
            }
            let mut datum = output.datum;
            if let (TypeDef::Record { fields }, Value::Record(values)) = (
                &reader.plan.types[expected.ty.ty.0 as usize],
                std::rc::Rc::make_mut(&mut datum.value),
            ) {
                for (&id, ty) in fields {
                    if !ty.optional && !values.contains_key(&id) {
                        let leaf = Datum::new(
                            Value::Reason(UnavailableReason::Refused),
                            self.existence.clone(),
                        );
                        values.insert(id, leaf.clone());
                        self.deferred.push((ty.ty, leaf));
                    }
                }
            }
            record.insert(key.0, datum);
        }
        if record.len() != contract.outputs.len() || self.records.contains_key(&id) {
            return Err("Incomplete or duplicate member".into());
        }
        self.records.insert(
            id,
            Datum::new(Value::Record(record), self.existence.clone()),
        );
        self.rows.push(OutputRow {
            id,
            order: std::rc::Rc::new(QueryOrder::Ordinal(self.rows.len() as u64)),
            record: Datum::new(
                Value::Reference(Reference::Handle(id)),
                self.existence.clone(),
            ),
        });
        Ok(())
    }
}

impl QueryBindings for Collection {
    fn input(
        &self,
        input: InputId,
        params: &PlanTable<ParameterId, Datum>,
    ) -> Result<QueryOutput, Refusal> {
        if self.input != input || !params.is_empty() {
            return Err({ eprintln!("REFUSED {}:{}", file!(), line!()); Refusal::InvalidInput });
        }
        Ok(QueryOutput {
            rows: self.rows.clone(),
            existence: self.existence.clone(),
            cursors: Default::default(),
        })
    }
    fn collection_point(&self, _: &FieldUse, _: &Datum) -> Result<QueryOutput, Refusal> {
        Err(Refusal::Refused)
    }
    fn identifies_instances(&self) -> bool {
        false
    }
    fn project(&self, operator: &Operator, rows: &[OutputRow]) -> Result<QueryOutput, Refusal> {
        if !matches!(operator,Operator::Members{interface,..} if self.interface==*interface) {
            return Err({ eprintln!("REFUSED {}:{}", file!(), line!()); Refusal::InvalidInput });
        }
        let rows = rows
            .iter()
            .map(|row| {
                let Value::Reference(Reference::Handle(id)) = *row.record.value else {
                    return Err({ eprintln!("REFUSED {}:{}", file!(), line!()); Refusal::InvalidInput });
                };
                let record = self.records.get(&id).ok_or_else(|| { eprintln!("REFUSED {}:{}", file!(), line!()); Refusal::Missing })?.clone();
                Ok(OutputRow {
                    record,
                    ..row.clone()
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(QueryOutput {
            rows,
            existence: self.existence.clone(),
            cursors: Default::default(),
        })
    }
}

impl Frame {
    pub fn query_members(
        &self,
        d: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        query: QueryId,
        source: &Collection,
        counters: &mut EvalCounters,
    ) -> HostResult<QueryOutput> {
        if self.hash != d.plan.hash() {
            return Err("Wrong reader".into());
        }
        let bindings = Default::default();
        let authority = Default::default();
        let mut world = self.world.clone();
        world.deferred = source.deferred.clone();
        let mut eval = Evaluator::new(
            &d.plan,
            &world,
            &self.session,
            identity,
            &bindings,
            &authority,
        );
        eval.query_bindings = Some(source);
        let output = checked(eval.query(query, &[], labels, 16_777_216, counters))?;
        commonfabric_core_exec::eval::composition::complete(&output)
            .then_some(output)
            .ok_or_else(|| "Incomplete projection".into())
    }
}
