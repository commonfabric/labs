//! Closed LIFE-7 functions use the ordinary evaluator and storage codecs.
//! Every input contributes to the result even if a branch ignores its value.

use commonfabric_core_ir::identity::SpaceIdentity;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};

use super::*;
use crate::{Value, World, cfc, client, eval::Evaluator};

pub(super) struct Runner<'a> {
    functions: BTreeMap<FieldUse, VerifiedPlan<'a>>,
    identity: SpaceIdentity,
    labels: LabelDictionary,
    session: cfc::Session,
}

impl<'a> Runner<'a> {
    pub fn new(input: &UpgradeCheckInput<'a>, store: &Store) -> Result<Self> {
        let mut functions = BTreeMap::new();
        for (dest, migration) in &input.migrations {
            let module = verify_plan(migration.module).map_err(|_| {
                Error::Rejected(UpgradeRejection::InvalidMigrationFunction(Target::Field(
                    dest.relation,
                    dest.field,
                )))
            })?;
            functions.insert(dest.clone(), module);
        }
        let labels = LabelDictionary::new();
        let session = cfc::Session::authenticated(
            "".into(),
            labels.public(),
            cfc::Access::default().clearances(0, Default::default()).0,
            vec![],
            vec![],
            0,
        );
        Ok(Self {
            functions,
            identity: store.space_identity()?,
            labels,
            session,
        })
    }

    /// Joins the rows of one identity into its row in `dest`. Whoever may know
    /// of the new row may know of each source, and what a function computed has
    /// no evidence of its own (LIFE-7).
    pub fn migrate(
        &mut self,
        input: &UpgradeCheckInput<'_>,
        dest: RelationId,
        sources: &BTreeMap<RelationId, Row>,
        classes: &mut labels::Classes,
        indexes: &[Index],
    ) -> Result<Row> {
        let mut row = sources
            .get(&dest)
            .or_else(|| sources.values().next())
            .ok_or(Error::InvalidGeneration)?
            .clone();
        if !sources.contains_key(&dest) {
            row.fields.clear();
            row.field_labels.clear();
            row.reference_labels.clear();
            row.visibility.clear();
            row.labels.derived = classes.restrict(0, row.labels.derived)?;
            row.labels.existence = classes.restrict(0, row.labels.existence)?;
            row.labels.link = classes.restrict(0, row.labels.link)?;
        }
        for (&source, other) in sources {
            if (row.owner, row.partition, row.issuer, &row.occurrence)
                != (
                    other.owner,
                    other.partition,
                    other.issuer,
                    &other.occurrence,
                )
            {
                return Err(Error::IncompatibleRows(row.id));
            }
            row.expiry = row.expiry.into_iter().chain(other.expiry).min();
            row.labels.existence =
                classes.restrict(row.labels.existence, other.labels.existence)?;
            row.labels.declared = classes.restrict(row.labels.declared, other.labels.declared)?;
            if source != dest {
                classes.keep_existence(input.current, source, &mut row)?;
            }
        }
        for field in input.migrations.keys().filter(|f| f.relation == dest) {
            // An attestation to the original bytes cannot certify the new row.
            row.labels.integrity = classes.restrict(0, row.labels.integrity)?;
            self.transform(input, field, sources, &mut row, classes)?;
        }
        classes.apply(input.candidate, dest, &mut row, indexes)?;
        Ok(row)
    }

    fn transform(
        &mut self,
        input: &UpgradeCheckInput<'_>,
        dest: &FieldUse,
        sources: &BTreeMap<RelationId, Row>,
        row: &mut Row,
        classes: &mut labels::Classes,
    ) -> Result<()> {
        let migration = &input.migrations[dest];
        let module = &self.functions[dest];
        let function = &module.functions[migration.function.0 as usize];
        let mut world = World::default();
        for &policy in module.policies.keys() {
            let label = labels::declaration(module, Some(policy))?;
            world.policies.insert(
                policy,
                self.labels
                    .intern(label)
                    .map_err(|_| Error::UnsupportedPolicy(policy))?,
            );
        }
        let mut args = Vec::new();
        let mut bound = self.labels.public();
        for source in &migration.inputs {
            let old = &sources[&source.relation];
            let id = source.field.0;
            let class = old
                .field_labels
                .get(&id)
                .copied()
                .unwrap_or(old.labels.derived);
            let mut value_label = self.labels.public();
            for c in [
                old.labels.declared,
                old.labels.integrity,
                old.labels.existence,
                old.labels.derived,
                old.labels.link,
                class,
            ] {
                if c == 0 {
                    continue;
                }
                let label = self
                    .labels
                    .intern(classes.get(c)?.clone())
                    .map_err(|_| Error::InvalidLabel(c))?;
                value_label = cfc::join(&mut self.labels, &value_label, &label)?;
            }
            let relation = &input.current.relations[&source.relation];
            let field = &relation.fields[&source.field];
            for policy in labels::existence_rules(input.current, source.relation).chain(field.floor)
            {
                let floor = self
                    .labels
                    .intern(labels::declaration(input.current, Some(policy))?)
                    .map_err(|_| Error::InvalidLabel(class))?;
                value_label = cfc::join(&mut self.labels, &value_label, &floor)?;
            }
            bound = cfc::join(&mut self.labels, &bound, &value_label)?;
            let arg = match old.fields.get(&id) {
                None => Datum::new(Value::Undefined, value_label),
                Some(value) => {
                    let datum = decode(input.current, source, old, value, &value_label)?;
                    if field.ty.optional {
                        Datum::new(Value::Some(datum), value_label)
                    } else {
                        datum
                    }
                }
            };
            args.push(arg);
        }
        let run = Evaluator::new(
            module,
            &world,
            &self.session,
            &self.identity,
            &Default::default(),
            &Default::default(),
        )
        .function(migration.function, args, &mut self.labels, 1_048_576)?;
        let result = run
            .result
            .map_err(|_| Error::Evaluation(Refusal::Refused))?;
        for label in [&run.branch_label, &result.label] {
            bound = cfc::join(&mut self.labels, &bound, label)?;
        }
        let mut terms = vec![&function.result_label];
        terms.extend(module.labels.get(&LabelTarget::FunctionResult {
            function: migration.function,
        }));
        while let Some(term) = terms.pop() {
            match term {
                LabelExpr::Declared { policy } => {
                    bound = cfc::join(&mut self.labels, &bound, &world.policies[policy])?
                }
                LabelExpr::Join { terms: more } => terms.extend(more),
                LabelExpr::Param { .. } => (),
                _ => return Err(Error::Evaluation(Refusal::Refused)),
            }
        }
        let label = self
            .labels
            .resolve(&bound)
            .map_err(|_| Error::InvalidGeneration)?;
        row.field_labels
            .insert(dest.field.0, classes.intern(label.clone())?);
        row.reference_labels.remove(&dest.field.0);
        let field = &input.candidate.relations[&dest.relation].fields[&dest.field];
        if matches!(*result.value, Value::Undefined)
            && (field.ty.optional
                || matches!(
                    input.candidate.types[field.ty.ty.0 as usize],
                    TypeDef::Optional { .. }
                ))
        {
            row.fields.remove(&dest.field.0);
        } else {
            row.fields.insert(
                dest.field.0,
                client::encode_field(input.candidate, field.ty.ty, &result)?,
            );
        }
        Ok(())
    }
}

fn decode(
    plan: &ExecutablePlan,
    source: &FieldUse,
    row: &Row,
    value: &Stored,
    label: &TimedLabel,
) -> Result<Datum> {
    // Scalar inputs avoid constructing a full snapshot for a single slot.
    let ty = plan.relations[&source.relation].fields[&source.field].ty.ty;
    let value = match (&plan.types[ty.0 as usize], value) {
        (TypeDef::Int, Stored::Int(n)) => Value::Int(*n),
        (TypeDef::Bool, Stored::Bool(b)) => Value::Bool(*b),
        _ => {
            let mut slot = commonfabric_core_store::image::Row::from(row.clone());
            slot.fields.retain(|k, _| *k == source.field.0);
            slot.field_labels.clear();
            slot.labels.existence = 0;
            slot.labels.derived = 0;
            slot.occurrence = None;
            slot.expiry = None;
            let mut world = World::default();
            client::update_rows(
                &mut world,
                &Default::default(),
                plan,
                vec![client::ConfirmedRow {
                    relation: source.relation,
                    row: slot,
                }],
                &Default::default(),
                label,
                &Default::default(),
            )?;
            let key = crate::RowKey {
                relation: source.relation,
                id: Id::from_bytes(row.id),
            };
            return Ok(world
                .rows
                .get(&key)
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })?
                .fields[&source.field]
                .clone());
        }
    };
    Ok(Datum::new(value, label.clone()))
}
