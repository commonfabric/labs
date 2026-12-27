//! Recognizes the text searches that a posting index over the stored, filtered
//! or mapped rows of a collection can answer, and the compiler's map over their
//! rank entries. Verification
//! establishes types, but a custom function with the same signature can change
//! the score, span coordinates, filtering or order.

use super::*;
use Operation::*;

fn slots(values: &[ValueId], n: u32) -> bool {
    values.iter().copied().eq((0..n).map(ValueId))
}

fn literal(plan: &ExecutablePlan, step: &Instruction, expected: Literal) -> bool {
    matches!(step.operation,Operation::Constant{constant} if matches!(&plan.constants[constant.0 as usize],super::Constant::Value{value,..} if *value==expected))
}

fn set(plan: &ExecutablePlan, step: &Instruction, local: LocalId, n: u32) -> bool {
    let Operation::Block { arm } = &step.operation else {
        return false;
    };
    let [unit, assign] = arm.body.instructions.as_slice() else {
        return false;
    };
    slots(&arm.arguments, n)
        && literal(plan, unit, Literal::Unit)
        && assign.operation
            == (LocalSet {
                local,
                value: ValueId(n - 1),
            })
        && arm.body.exit
            == (Exit::Yield {
                value: Some(ValueId(n)),
            })
}

/// Each map allocates a result array at slot n, advances one local index
/// from zero through the source length, and pushes one result per iteration.
fn mapping<'a>(
    plan: &ExecutablePlan,
    steps: &'a [Instruction],
    n: u32,
    source: u32,
    local: LocalId,
) -> Option<&'a [Instruction]> {
    let [array, len, zero, init, step] = steps else {
        return None;
    };
    let Loop { initial, body } = &step.operation else {
        return None;
    };
    let [get, lt, test] = body.instructions.as_slice() else {
        return None;
    };
    let If { condition, yes, no } = &test.operation else {
        return None;
    };
    let i = n + 4;
    let entry = i + 2;
    let [unit] = no.body.instructions.as_slice() else {
        return None;
    };
    let [fetch, one, add, next, projection @ .., push, done] = yes.body.instructions.as_slice()
    else {
        return None;
    };
    let end = entry + yes.body.instructions.len() as u32 - 1;
    if array.operation != (ArrayNew { elements: vec![] })
        || len.operation
            != (ArrayLen {
                array: ValueId(source),
            })
        || !literal(plan, zero, Literal::Int { value: 0 })
        || !set(plan, init, local, n + 3)
        || !slots(initial, i)
        || get.operation != (LocalGet { local })
        || lt.operation
            != (IntCompare {
                op: Comparison::Less,
                left: ValueId(i),
                right: ValueId(n + 1),
            })
        || *condition != ValueId(i + 1)
        || !slots(&yes.arguments, entry)
        || !slots(&no.arguments, entry)
        || !literal(plan, unit, Literal::Unit)
        || no.body.exit
            != (Exit::Branch {
                target: Branch {
                    depth: 1,
                    kind: BranchKind::Leave,
                    arguments: vec![ValueId(entry)],
                },
            })
        || body.exit
            != (Exit::Branch {
                target: Branch {
                    depth: 0,
                    kind: BranchKind::Continue,
                    arguments: initial.clone(),
                },
            })
        || fetch.operation
            != (ArrayGet {
                array: ValueId(source),
                index: ValueId(i),
                out_of_range: OutOfRange::Fault,
            })
        || !literal(plan, one, Literal::Int { value: 1 })
        || add.operation
            != (IntArithmetic {
                op: Arithmetic::Add,
                left: ValueId(i),
                right: ValueId(entry + 1),
            })
        || !set(plan, next, local, entry + 3)
        || push.operation
            != (ArrayPush {
                array: ValueId(n),
                value: ValueId(end - 2),
            })
        || !literal(plan, done, Literal::Unit)
        || yes.body.exit
            != (Exit::Yield {
                value: Some(ValueId(end)),
            })
    {
        return None;
    }
    Some(projection)
}

fn record(step: &Instruction, fields: [(u32, u32); 3]) -> bool {
    matches!(&step.operation,RecordNew{fields:entries} if entries.iter().map(|f|(f.field,f.value.0)).eq(fields))
}

fn canonical(
    plan: &ExecutablePlan,
    function: FunctionId,
    projection: Option<(RelationId, FunctionId)>,
) -> Option<&SearchSpec> {
    let body = &plan.functions[function.0 as usize].body;
    let (rank, keys, target, local) = if let Some((relation, function)) = projection {
        let [resolve, call] = mapping(plan, body.instructions.get(..5)?, 2, 0, LocalId(0))? else {
            return None;
        };
        if body.parameters.len() != 2
            || resolve.operation
                != (RowResolve {
                    relation,
                    row: ValueId(8),
                })
            || call.operation
                != (Call {
                    function,
                    arguments: vec![ValueId(12)],
                })
        {
            return None;
        }
        (5, 2, 1, 1)
    } else {
        if body.parameters.len() != 3 {
            return None;
        }
        (0, 1, 2, 0)
    };
    let SearchRanks {
        keys: k,
        target: t,
        spec,
    } = &body.instructions.get(rank)?.operation
    else {
        return None;
    };
    let n = body.parameters.len() as u32 + rank as u32 + 1;
    if k.0 != keys
        || t.0 != target
        || body.exit
            != (Exit::Return {
                value: Some(ValueId(n)),
            })
    {
        return None;
    }
    let entry = n + 6;
    let get = |r, field| RecordGet {
        record: ValueId(r),
        field,
    };
    let [position, score, item, spans, coords @ .., hit, output] = mapping(
        plan,
        &body.instructions[rank + 1..],
        n,
        n - 1,
        LocalId(local),
    )?
    else {
        return None;
    };
    let [field, start, end, span] =
        mapping(plan, coords, entry + 8, entry + 7, LocalId(local + 1))?
    else {
        return None;
    };
    let s = entry + 14;
    (position.operation == get(entry, 0)
        && score.operation == get(entry, 1)
        && item.operation
            == (ArrayGet {
                array: ValueId(0),
                index: ValueId(entry + 4),
                out_of_range: OutOfRange::Fault,
            })
        && spans.operation == get(entry, 2)
        && field.operation == get(s, 0)
        && start.operation == get(s, 1)
        && end.operation == get(s, 2)
        && record(span, [(1, s + 4), (2, s + 5), (0, s + 6)])
        && record(hit, [(0, entry + 6), (1, entry + 5), (2, entry + 8)])
        && record(output, [(0, entry + 4), (1, entry + 13), (2, entry + 5)]))
    .then_some(spec)
}

/// A text search over stored columns of one relation. The rows' values and
/// labels in `fields`, taken in order, decide everything that a posting index
/// for it holds. The other members decide only how a query reads that index.
#[derive(Clone, Debug)]
pub struct StoredTextSearch<'a> {
    pub relation: RelationId,
    pub fields: Vec<FieldId>,
    pub spec: SearchSpec,
    pub target: &'a QueryArgument,
    /// The query evaluates its own function over the rank entries.
    pub ranked: bool,
}

/// A text search over the rows that filters and maps of one stored relation
/// give (SEARCH-38, SEARCH-39). What a posting index for it holds follows from
/// its functions as well as from the rows.
#[derive(Clone, Debug)]
pub struct ComputedTextSearch<'a> {
    pub relation: RelationId,
    /// Gives the searched texts of a row.
    pub key: FunctionId,
    /// Admits a row, before any comparison.
    pub filter: Option<FunctionId>,
    /// Each comparison of the filter: the row's side and the parameter.
    pub parts: Vec<(FunctionId, &'a QueryArgument)>,
    /// Gives the row of a hit.
    pub project: Option<FunctionId>,
    pub spec: &'a SearchSpec,
    pub target: &'a QueryArgument,
}

impl ExecutablePlan {
    /// The relation and the operator of a search that reads one stored scan,
    /// where nothing else reads that scan.
    fn scanned_search<'a>(&self, query: &'a QueryDef) -> Option<(RelationId, &'a Operator)> {
        let [scan, search, ..] = query.nodes.as_slice() else {
            return None;
        };
        let Operator::Scan { relation } = scan.operator else {
            return None;
        };
        let only = self.relations[&relation].scope == Scope::PerSpace
            && query.row_set_mode == RowSetMode::Strict
            && query.guards.is_empty()
            && !query.nodes[2..].iter().any(|n| n.operator.reads(NodeId(0)));
        only.then_some((relation, &search.operator))
    }

    /// Recognizes a text search over filtered or mapped rows of a stored
    /// collection that a posting index can answer. The caller checks that the
    /// functions read only a row.
    pub fn computed_text_search<'a>(
        &'a self,
        query: &'a QueryDef,
    ) -> Option<ComputedTextSearch<'a>> {
        let (relation, search) = self.scanned_search(query)?;
        if self.relations[&relation].source != RelationSource::Stored {
            return None;
        }
        let Operator::IndexedSearch {
            sources,
            target,
            function,
            ..
        } = search
        else {
            return None;
        };
        let [source] = sources.as_slice() else {
            return None;
        };
        let IndexDef::Search {
            key,
            filter,
            parts,
            spec,
            ..
        } = &self.relations[&relation].indexes[&source.index]
        else {
            return None;
        };
        if !matches!(spec, SearchSpec::Text { .. }) || canonical(self, *function, None)? != spec {
            return None;
        }
        Some(ComputedTextSearch {
            relation,
            key: *key,
            filter: *filter,
            parts: parts.iter().copied().zip(&source.parts).collect(),
            project: source.project,
            spec,
            target,
        })
    }

    /// Recognizes a text search over columns as they are stored, that one scan
    /// feeds and nothing else reads around. A search that neither this nor
    /// [`Self::computed_text_search`] recognizes runs on the recomputing
    /// evaluator.
    pub fn stored_text_search<'a>(&'a self, query: &'a QueryDef) -> Option<StoredTextSearch<'a>> {
        let plan = self;
        let (relation, search) = plan.scanned_search(query)?;
        let def = &plan.relations[&relation];
        let (fields, spec, target, ranked) = match search {
            Operator::TextSearch {
                index,
                text,
                mode,
                prefix,
                ..
            } => {
                let IndexDef::Text {
                    fields,
                    filter: None,
                    ..
                } = &def.indexes[index]
                else {
                    return None;
                };
                (
                    fields.iter().map(|f| f.column).collect(),
                    SearchSpec::Text {
                        weights: Some(fields.iter().map(|f| f.weight).collect()),
                        any: *mode == TextMatch::Any,
                        prefix: *prefix,
                    },
                    text,
                    false,
                )
            }
            Operator::IndexedSearch {
                sources,
                target,
                function,
                ..
            } => {
                let [source] = sources.as_slice() else {
                    return None;
                };
                let IndexDef::Search {
                    key,
                    filter: None,
                    parts,
                    spec,
                    ..
                } = &def.indexes[&source.index]
                else {
                    return None;
                };
                if !parts.is_empty()
                    || source.project.is_some()
                    || canonical(plan, *function, None)? != spec
                {
                    return None;
                }
                (
                    plan.text_columns(*key, relation)?,
                    spec.clone(),
                    target,
                    true,
                )
            }
            Operator::RecomputedSearch {
                target,
                function,
                direction: Direction::Descending,
                ..
            } => {
                // Row-reference keys can lower to a rank loop. Accept only the
                // direct column extractor over the original scan.
                let f = &plan.functions[function.0 as usize];
                let [key] = f.calls.iter().copied().collect::<Vec<_>>()[..] else {
                    return None;
                };
                let spec = canonical(plan, *function, Some((relation, key)))?;
                let columns = plan.text_columns(key, relation)?;
                let SearchSpec::Text { weights, .. } = spec else {
                    return None;
                };
                if !def.indexes.values().any(|index| matches!(index,
                    IndexDef::Text {fields,filter:None,..} if fields.len() == columns.len()
                        && fields.iter().enumerate().all(|(i,field)| field.column == columns[i]
                        && Some(&field.weight) == weights.as_ref().map_or(Some(&Number::new(1.0)), |w| w.get(i))))) {
                    return None;
                }
                (columns, spec.clone(), target, true)
            }
            _ => return None,
        };
        if !matches!(spec, SearchSpec::Text { .. }) || !plan.can_index_text(relation, &fields) {
            return None;
        }
        Some(StoredTextSearch {
            relation,
            fields,
            spec,
            target,
            ranked,
        })
    }
}
