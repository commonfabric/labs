//! A batched read over resolved instance references in collection order.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::identity::Id;

/// A resolved instance and the installed plan that exports the requested interface.
#[derive(Clone, Copy)]
pub struct InstanceReference {
    pub plan: Id,
    pub instance: Id,
}

/// An evaluation failed, or returned a different key set from the authorized batch.
#[derive(Debug, Eq, PartialEq)]
pub enum ReadError<E> {
    ConflictingPlan,
    Evaluation(E),
    ResultKeys,
}

/// Evaluates each distinct plan once, then restores the order and multiplicity
/// of the collection. The host resolves stable references and checks interface
/// compatibility before this call. The evaluator runs every group under the
/// same caller context and returns only authorized observations.
pub fn read_instances<T: Clone, E>(
    references: &[InstanceReference],
    mut evaluate: impl FnMut(Id, &BTreeSet<Id>) -> Result<BTreeMap<Id, T>, E>,
) -> Result<Vec<T>, ReadError<E>> {
    let mut groups = BTreeMap::<Id, BTreeSet<Id>>::new();
    let mut instance_plans = BTreeMap::<Id, Id>::new();
    for reference in references {
        if instance_plans
            .insert(reference.instance, reference.plan)
            .is_some_and(|previous| previous != reference.plan)
        {
            return Err(ReadError::ConflictingPlan);
        }
        groups
            .entry(reference.plan)
            .or_default()
            .insert(reference.instance);
    }
    let mut evaluated = BTreeMap::new();
    for (plan, instances) in groups {
        let views = evaluate(plan, &instances).map_err(ReadError::Evaluation)?;
        if !views.keys().eq(&instances) {
            return Err(ReadError::ResultKeys);
        }
        evaluated.insert(plan, views);
    }
    references
        .iter()
        .map(|reference| {
            evaluated
                .get(&reference.plan)
                .and_then(|views| views.get(&reference.instance))
                .cloned()
                .ok_or(ReadError::ResultKeys)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> Id {
        format!("cfrow1:{n:064x}").parse().unwrap()
    }

    #[test]
    fn evaluates_once_per_plan_preserving_occurrence_order_and_multiplicity() {
        for (count, plan_count) in [(50, 3), (500, 5)] {
            let mut references: Vec<_> = (0..count)
                .map(|index| InstanceReference {
                    plan: id(index % plan_count),
                    instance: id(count + index),
                })
                .collect();
            references.push(references[1]);
            let mut batches = BTreeMap::new();
            let output = read_instances(&references, |plan, instances| {
                assert!(batches.insert(plan, instances.len()).is_none());
                Ok::<_, ()>(
                    instances
                        .iter()
                        .map(|&instance| (instance, (plan, instance)))
                        .collect(),
                )
            })
            .unwrap();
            assert_eq!(batches.len(), plan_count);
            assert_eq!(batches.values().sum::<usize>(), count);
            assert_eq!(
                output,
                references
                    .iter()
                    .map(|reference| (reference.plan, reference.instance))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn an_inconsistent_instance_plan_is_refused_before_evaluation() {
        let references = [
            InstanceReference {
                plan: id(1),
                instance: id(2),
            },
            InstanceReference {
                plan: id(3),
                instance: id(2),
            },
        ];
        assert_eq!(
            read_instances::<(), ()>(&references, |_, _| panic!("Read must not begin")),
            Err(ReadError::ConflictingPlan)
        );
    }

    #[test]
    fn a_refused_group_or_incomplete_result_yields_no_collection() {
        let references = [
            InstanceReference {
                plan: id(1),
                instance: id(2),
            },
            InstanceReference {
                plan: id(3),
                instance: id(4),
            },
        ];
        assert_eq!(
            read_instances(&references, |plan, _| {
                if plan == id(3) {
                    Err("access denied")
                } else {
                    Ok([(id(2), 7)].into())
                }
            }),
            Err(ReadError::Evaluation("access denied"))
        );
        assert_eq!(
            read_instances(&references, |_, _| Ok::<_, ()>(BTreeMap::<Id, ()>::new())),
            Err(ReadError::ResultKeys)
        );
    }
}
