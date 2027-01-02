//! Finds the functions of which an equal call does the same again.

use commonfabric_core_ir::plan::*;

use super::VerifiedPlan;

impl VerifiedPlan<'_> {
    /// Whether everything that a call of this function does follows from its
    /// arguments, their labels and the control label at its start. That holds
    /// for the value, for every label and for the work, which a reader can
    /// observe through a limit. A `RowGet` counts as a field of a record. The
    /// caller has to find out whether one read a stored row instead.
    pub fn repeats(&self, function: FunctionId) -> bool {
        self.checks
            .get()
            .repeatable
            .get_or_init(|| repeatable(self))
            .get(function.0 as usize)
            .is_some_and(|repeats| *repeats)
    }
}

fn repeatable(plan: &VerifiedPlan<'_>) -> Vec<bool> {
    let functions = &plan.executable().functions;
    let mut repeats = vec![true; functions.len()];
    let mut callers = vec![Vec::new(); functions.len()];
    let mut excluded = Vec::new();
    for (index, function) in functions.iter().enumerate() {
        let mut follows = function.kind == FunctionKind::Pure;
        function.body.operations(&mut |operation| {
            follows &= follows_from_operands(operation);
            if let Operation::Call { function, .. }
            | Operation::ArraySort {
                compare: function, ..
            } = operation
            {
                callers[function.0 as usize].push(index);
                // The label of such a result is compared with everything that
                // the run did, also before this call.
                follows &= plan.static_result(*function).is_none();
                // Two installations can endorse different transformations of
                // the same plan. A caller would keep the endorsement with the result.
                follows &= !plan.interface.transformations.contains_key(function);
            }
        });
        if !follows {
            repeats[index] = false;
            excluded.push(index);
        }
    }
    while let Some(index) = excluded.pop() {
        for &caller in &callers[index] {
            if std::mem::take(&mut repeats[caller]) {
                excluded.push(caller);
            }
        }
    }
    repeats
}

fn follows_from_operands(operation: &Operation) -> bool {
    use Operation::*;
    operation.uses_operands_only()
        || operation.merges_values()
        || matches!(
            operation,
            Call { .. }
                | ArraySort { .. }
                | RowGet { .. }
                | ReasonIs { .. }
                | BlobType { .. }
                | BlobSize { .. }
                | BlobEq { .. }
                | Library {
                    op: LibraryOpId::UNAVAILABLE | LibraryOpId::JSON_DECODE,
                    ..
                }
        )
}

#[test]
fn an_operation_that_reads_more_than_its_operands_is_computed_each_time() {
    use Operation::*;
    let (value, arguments) = (ValueId(0), vec![]);
    let library = |op| Library {
        op,
        arguments: vec![],
        regex: None,
    };
    for operation in [
        Context {
            value: ContextValue::Time,
        },
        Context {
            value: ContextValue::SessionKey,
        },
        Query {
            query: QueryId(0),
            arguments,
            cardinality: Cardinality::Many,
        },
        RowScan {
            relation: RelationId(0),
        },
        RowExists { row: value },
        FieldGet { reference: value },
        CollectionRead { collection: value },
        MyRole {
            viewer: value,
            reference: None,
        },
        ReasonOf {
            input: ParameterId(0),
        },
        library(LibraryOpId::SPACE_MEMBERS),
        library(LibraryOpId::TEXT_VERSION),
        library(LibraryOpId::TEXT_RANGE),
    ] {
        assert!(!follows_from_operands(&operation), "{operation:?}");
    }
    assert!(follows_from_operands(&RowGet {
        row: value,
        field: FieldId(0)
    }));
}
