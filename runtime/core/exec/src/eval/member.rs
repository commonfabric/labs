//! A provider query runs at the reader's pinned source position. Arguments
//! and results cross a dictionary boundary independently.

use super::*;
use commonfabric_core_verify::{MemberResult, Translation};
use std::{cell::RefCell, rc::Rc};

/// Keeps an already admitted executable and its imports alive for one read.
pub trait SourcePlan {
    fn plan(&self) -> VerifiedPlan<'_>;
    fn identity(&self) -> Option<&SpaceIdentity> {
        None
    }
}

impl SourcePlan for commonfabric_core_verify::InstalledPlan {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.verified()
    }
}

/// The provider's rows, identities and policy snapshot have the lifetime
/// of this reader's projection. A new projection replaces the whole source.
pub struct QuerySource {
    plan: Rc<dyn SourcePlan>,
    world: World,
    session: Session,
    labels: Option<RefCell<LabelDictionary>>,
    audience: TimedLabel,
    indexes: RefCell<crate::runtime::ProviderIndexes>,
}

#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub query: QueryId,
    pub world: &'a World,
    pub plan: &'a VerifiedPlan<'a>,
    pub session: &'a Session,
    pub indexes: &'a RefCell<crate::runtime::ProviderIndexes>,
}

fn join(
    labels: &mut LabelDictionary,
    a: &TimedLabel,
    b: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    labels.join_ids(a, b).map_err(|_| Refusal::Refused)
}

fn translate(
    value: &Datum,
    shape: &Translation,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<Datum, Refusal> {
    *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
    let data = match (shape, &*value.value) {
        (Translation::Copy, _) | (Translation::Optional(_), Value::Undefined) => {
            return Ok(value.clone());
        }
        (Translation::Optional(ty), Value::Some(v)) => {
            Value::Some(translate(v, ty, labels, remaining)?)
        }
        (Translation::Array(ty), Value::Array(items)) => Value::Array(
            items
                .iter()
                .map(|v| translate(v, ty, labels, remaining))
                .collect::<Result<_, _>>()?,
        ),
        (Translation::Record(columns), Value::Record(fields)) => {
            let mut result = PlanTable::new();
            for column in columns {
                if let Some(v) = fields.get(&column.source) {
                    result.insert(
                        column.target,
                        translate(v, &column.value, labels, remaining)?,
                    );
                } else if !column.optional {
                    return Err(Refusal::Missing);
                }
            }
            Value::Record(result)
        }
        _ => return Err(Refusal::InvalidInput),
    };
    let label = labels
        .without_authorship(&value.label)
        .map_err(|_| Refusal::Refused)?;
    Ok(Datum::new(data, label))
}

/// Select columns before transferring a row. Membership and ordering are
/// observations even when the selected window is empty.
pub fn result(
    shape: &MemberResult,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<Datum, Refusal> {
    let mut membership = output.existence.clone();
    if let Some(floor) = floor {
        membership = join(labels, &membership, floor)?;
    }
    if output.rows.len() > commonfabric_core_oplib::collections::MAX_ELEMENTS {
        return Err(Refusal::Limit);
    }
    let mut values = Vec::with_capacity(output.rows.len());
    for row in &output.rows {
        let missing;
        let source = match shape.column {
            Some(field) => match row.field(field) {
                Ok(value) => value,
                Err(Refusal::Missing) if matches!(shape.value, Translation::Optional(_)) => {
                    missing = Datum::new(Value::Undefined, row.record.label.clone());
                    &missing
                }
                Err(error) => return Err(error),
            },
            None => &row.record,
        };
        let mut value = translate(source, &shape.value, labels, remaining)?;
        value.label = join(labels, &value.label, &row.record.label)?;
        membership = join(labels, &membership, &row.record.label)?;
        values.push(value);
    }
    if shape.sequence {
        return Ok(Datum::new(Value::Array(values), membership));
    }
    if values.len() != 1 {
        return Err(Refusal::InvalidInput);
    }
    let mut value = values.pop().ok_or(Refusal::Missing)?;
    value.label = join(labels, &value.label, &membership)?;
    Ok(value)
}

/// A cross-space transfer rebuilds nested values, even where the provider
/// shared a child. Count each occurrence before copying the result.
fn transfer_size(value: &Datum) -> Result<usize, Refusal> {
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;
    let mut stack = vec![value];
    let mut bytes = 0;
    while let Some(item) = stack.pop() {
        bytes += item.value.allocation_bytes();
        if bytes > MAX_VALUE_BYTES {
            return Err(Refusal::Limit);
        }
        stack.extend(item.value.children());
    }
    Ok(bytes)
}

impl QuerySource {
    pub fn new(
        plan: Rc<dyn SourcePlan>,
        world: World,
        session: Session,
        labels: Option<LabelDictionary>,
        audience: TimedLabel,
    ) -> Self {
        Self {
            plan,
            world,
            session,
            labels: labels.map(RefCell::new),
            audience,
            indexes: Default::default(),
        }
    }

    /// Returns the space of the first withheld member this source has read.
    pub(crate) fn withheld_read(&self) -> Option<crate::runtime::WithheldSource> {
        self.world.withheld.read()
    }

    pub(crate) fn call(
        &self,
        reader: &Evaluator<'_>,
        contract: &ContractQuery,
        argument: &Datum,
        labels: &mut LabelDictionary,
        remaining: &mut u64,
    ) -> Result<(Datum, usize), Refusal> {
        if reader.session.principal_key() != self.session.principal_key()
            || !cfc::readable(argument, reader.session.clearance(), labels)
                .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
        let plan = self.plan.plan();
        let binding = reader
            .plan
            .member_query(contract, &plan)
            .ok_or(Refusal::InvalidInput)?;
        let view = &plan.views[&binding.result.view];
        let argument = translate(argument, &binding.argument, labels, remaining)?;
        let mut evaluate = |argument: Datum, dictionary: &mut LabelDictionary| {
            let mut counters = EvalCounters::default();
            let output = Evaluator {
                provider_indexes: Some(Lookup {
                    query: view.query,
                    plan: &plan,
                    world: &self.world,
                    session: &self.session,
                    indexes: &self.indexes,
                }),
                ..Evaluator::new(
                    &plan,
                    &self.world,
                    &self.session,
                    self.plan.identity().unwrap_or(reader.identity),
                    &Default::default(),
                    &Default::default(),
                )
            }
            .query(
                view.query,
                &[argument],
                dictionary,
                *remaining,
                &mut counters,
            )?;
            *remaining = remaining
                .checked_sub(counters.fuel_used)
                .ok_or(Refusal::Limit)?;
            let floor = match view.label {
                LabelExpr::Declared { policy } => {
                    Some(self.world.policies.get(&policy).ok_or(Refusal::Refused)?)
                }
                _ => None,
            };
            let answer = result(&binding.result, &output, floor, dictionary, remaining)?;
            let bytes = transfer_size(&answer)?;
            Ok::<_, Refusal>((answer, bytes))
        };
        let (value, bytes) = if let Some(source) = &self.labels {
            let mut dictionary = source.try_borrow_mut().map_err(|_| Refusal::Limit)?;
            let arg = crate::across::transfer(&argument, labels, &mut dictionary)?;
            let (value, bytes) = evaluate(arg, &mut dictionary)?;
            (
                crate::across::transfer_observing(&value, &dictionary, labels, &self.audience)?,
                bytes,
            )
        } else {
            evaluate(argument, labels)?
        };
        if !cfc::readable(&value, reader.session.clearance(), labels)
            .map_err(|_| Refusal::Refused)?
        {
            return Err(Refusal::Refused);
        }
        Ok((value, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Clearance, MemoPosition, make_principal};

    #[test]
    fn the_provider_seeks_only_the_callers_matching_rows() {
        let source = r#"
import {pattern,type PatternState,type PerUser,type Default} from "@commonfabric/pattern-language";
type State={items:PerUser<Default<{repo:string}[],[]>>};
export const Store=pattern((s:PatternState<State>)=>({
    byRepo:(q:{repo:string})=>s.items.filter(r=>r.repo===q.repo).map(r=>r.repo)
}));
"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}");
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let query = plan.views.values().next().unwrap().query;
        let (relation, key) = commonfabric_core_verify::member_lookup(&plan, query).unwrap();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            Clearance::new(
                &make_principal(0, &[Atom::User("reader".into())]),
                &[],
                MemoPosition::default(),
            ),
            vec![1],
            vec![],
            0,
        );
        let identity = SpaceIdentity::new(&[7; 32]);
        let text = |s: &str| Datum::new(Value::Text(s.into()), public.clone());
        for n in [100u64, 10_000] {
            let mut world = World::default();
            world.existence.insert(relation, public.clone());
            world
                .field_labels
                .insert((relation, key.field), public.clone());
            for i in 0..n {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&i.to_be_bytes());
                let id = RowKey {
                    relation,
                    id: Id::from_bytes(bytes),
                };
                world.rows.insert(
                    id.clone(),
                    crate::Row {
                        existence: public.clone(),
                        fields: [(key.field, text(if i < 3 { "match" } else { "unrelated" }))]
                            .into(),
                    },
                );
                world.row_order.insert(id.clone(), (n - i, public.clone()));
                world
                    .partitions
                    .insert(id, vec![if i == 0 { 2 } else { 1 }]);
            }
            let indexes = RefCell::new(crate::runtime::ProviderIndexes::default());
            // The first caller can run out of fuel building the range. The
            // same snapshot must still offer a seek to a later caller.
            let mut counts = EvalCounters::default();
            assert!(
                indexes
                    .borrow_mut()
                    .candidates(
                        &Evaluator::new(
                            &verified,
                            &world,
                            &session,
                            &identity,
                            &Default::default(),
                            &Default::default()
                        ),
                        (relation, key.field),
                        &text("match"),
                        &mut counts,
                        n * 64,
                        &mut labels
                    )
                    .is_none()
            );
            assert_eq!(counts.index_rows, 1);

            let mut read = |needle: &str, indexed: bool| {
                let args = [Datum::new(
                    Value::Record([(0, text(needle))].into()),
                    public.clone(),
                )];
                let mut counts = EvalCounters::default();
                let output = Evaluator {
                    provider_indexes: indexed.then_some(Lookup {
                        query,
                        plan: &verified,
                        world: &world,
                        session: &session,
                        indexes: &indexes,
                    }),
                    ..Evaluator::new(
                        &verified,
                        &world,
                        &session,
                        &identity,
                        &Default::default(),
                        &Default::default(),
                    )
                }
                .query(query, &args, &mut labels, 100_000_000, &mut counts)
                .unwrap();
                let data = output
                    .rows
                    .into_iter()
                    .map(|r| (r.id, r.record))
                    .collect::<Vec<_>>();
                ((output.existence, data), counts)
            };
            let (expected, full) = read("match", false);
            assert_eq!(expected.1.len(), 2);
            assert_eq!(full.rows_scanned, n - 1);
            let (cold, build) = read("match", true);
            assert_eq!(cold, expected);
            assert_eq!(build.index_rows, n - 1);
            let (warm, seek) = read("match", true);
            assert_eq!(warm, expected);
            assert_eq!(
                (seek.lookups, seek.index_rows, seek.rows_scanned),
                (1, 0, 2)
            );
            let (empty, miss) = read("missing", true);
            assert_eq!(empty, read("missing", false).0);
            assert_eq!((miss.index_rows, miss.rows_scanned), (0, 1));

            let private = labels
                .intern(commonfabric_core_kernel::Label {
                    confidentiality: vec![vec![Atom::User("other".into())]],
                    integrity: vec![],
                })
                .unwrap();
            for row in world.rows.values_mut() {
                row.fields.get_mut(&key.field).unwrap().label = private.clone();
            }
            let mut fresh = crate::runtime::ProviderIndexes::default();
            let mut counts = EvalCounters::default();
            assert!(
                fresh
                    .candidates(
                        &Evaluator::new(
                            &verified,
                            &world,
                            &session,
                            &identity,
                            &Default::default(),
                            &Default::default()
                        ),
                        (relation, key.field),
                        &text("match"),
                        &mut counts,
                        100_000_000,
                        &mut labels
                    )
                    .is_none()
            );
            assert_eq!(counts.index_rows, 1);
        }
    }
}
