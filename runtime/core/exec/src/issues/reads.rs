//! What decides the events of a trigger query, as its plan declares it.
use commonfabric_core_ir::plan::*;
use std::collections::BTreeSet;

/// What decides the events that a query sends.
pub struct Reads {
    /// The relations whose rows decide them, with those of the markers.
    pub relations: BTreeSet<RelationId>,
    /// The bindings whose values decide them.
    pub inputs: BTreeSet<InputId>,
    /// Whether they also depend on who evaluates the query.
    pub viewer: bool,
}

/// Returns `None` where something else can decide the events: a clock, a wish,
/// a response, or rows of another instance.
pub fn reads(plan: &ExecutablePlan, query: QueryId) -> Option<Reads> {
    let query = plan.queries.get(&query)?;
    let functions = query.dependencies(plan).functions;
    if !logged(query) {
        return None;
    }
    for id in &functions {
        for read in &plan.functions.get(id.0 as usize)?.effects.reads.queries {
            if !logged(plan.queries.get(read)?) {
                return None;
            }
        }
    }
    let mut reads = Reads {
        relations: BTreeSet::new(),
        inputs: BTreeSet::new(),
        viewer: query.viewer_dependent,
    };
    for input in &query.inputs {
        match input {
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => {
                reads.relations.insert(*relation);
            }
            ViewInput::ThroughField { field, target } => {
                reads.relations.extend([field.relation, *target]);
            }
            ViewInput::Binding { input } => {
                let mut rules = plan.rules.keys();
                if plan.inputs.get(input)?.wish.is_some()
                    || rules.any(|&id| crate::outbox::native::input(plan, id) == Some(*input))
                {
                    return None;
                }
                reads.inputs.insert(*input);
            }
            ViewInput::Viewer => reads.viewer = true,
            _ => return None,
        }
    }
    for id in reachable(plan, functions.iter().copied())? {
        let body = &plan.functions.get(id.0 as usize)?.body;
        if body.contains_op(|op| !computes(op)) {
            return None;
        }
    }
    reads.relations.extend(markers(plan, functions)?);
    Some(reads)
}

/// The marker relations of the calls that `functions` can reach. A plan does
/// not declare a read of a marker among the effects of a function.
pub fn markers(
    plan: &ExecutablePlan,
    functions: impl IntoIterator<Item = FunctionId>,
) -> Option<BTreeSet<RelationId>> {
    let writer = |r: &RuleDef| matches!(r.principal, RulePrincipal::Writer { .. });
    if !plan.rules.values().any(writer) {
        return Some(BTreeSet::new());
    }
    let found = std::cell::RefCell::new(BTreeSet::new());
    for id in reachable(plan, functions)? {
        plan.functions.get(id.0 as usize)?.body.contains_op(|op| {
            if let Operation::Issue { rule, .. } = op {
                found.borrow_mut().insert(RelationId(rule.0));
            }
            false
        });
    }
    Some(found.into_inner())
}

/// Whether no call that `functions` can reach has a key. An owner then has one
/// state of each.
pub fn keyless(
    plan: &ExecutablePlan,
    functions: impl IntoIterator<Item = FunctionId>,
) -> Option<bool> {
    let empty = |op: &Operation| {
        matches!(op, Operation::Constant { constant }
            if matches!(plan.constants.get(constant.0 as usize),
                Some(Constant::Value { value: Literal::String { value }, .. }) if value.index_key().is_empty()))
    };
    for id in reachable(plan, functions)? {
        let mut blocks = vec![&plan.functions.get(id.0 as usize)?.body];
        while let Some(block) = blocks.pop() {
            let mut next = block.parameters.len() as u32;
            let mut absent = BTreeSet::new();
            for step in &block.instructions {
                if let Operation::Issue { key, .. } = &step.operation
                    && !absent.contains(key)
                {
                    return Some(false);
                }
                step.operation.push_blocks(&mut blocks);
                if step.result.is_some() {
                    if empty(&step.operation) {
                        absent.insert(ValueId(next));
                    }
                    next += 1;
                }
            }
        }
    }
    Some(true)
}

/// `functions` with every function that they call, also through a query.
pub(super) fn reachable(
    plan: &ExecutablePlan,
    functions: impl IntoIterator<Item = FunctionId>,
) -> Option<BTreeSet<FunctionId>> {
    let mut pending = Vec::from_iter(functions);
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if seen.insert(id) {
            let function = plan.functions.get(id.0 as usize)?;
            pending.extend(&function.calls);
            for query in &function.effects.reads.queries {
                pending.extend(plan.queries.get(query)?.dependencies(plan).functions);
            }
        }
    }
    Some(seen)
}

/// Whether a function, or one that it calls, can read a field of an instance
/// through a reference with this interface.
pub fn reads_instance(plan: &ExecutablePlan, function: FunctionId, interface: InterfaceId) -> bool {
    reachable(plan, [function]).is_none_or(|functions| {
        functions.iter().any(|id| {
            plan.functions[id.0 as usize].body.contains_op(|op| {
                let Operation::Library { op, .. } = op else {
                    return false;
                };
                op.member_parts().is_some_and(|(_, receiver, _)| {
                    matches!(plan.types.get(receiver.0 as usize), Some(TypeDef::Reference {
                        kind: RefKind::Instance { interface: read },
                    }) if *read == interface)
                })
            })
        })
    })
}

/// Whether the rows of its relations decide the result of `query` for every
/// reader. Other operators read presence, another pattern, or an index that
/// can change without a commit. A lookup in the result of another query would
/// need a look at that query too. A query that skips rows omits the ones that
/// its reader may not see.
fn logged(query: &QueryDef) -> bool {
    query.row_set_mode == RowSetMode::Strict
        && query.nodes.iter().all(|node| {
            matches!(
                node.operator,
                Operator::Scan { .. }
                    | Operator::Input { .. }
                    | Operator::Lookup { .. }
                    | Operator::Filter { .. }
                    | Operator::Map { .. }
                    | Operator::Join { .. }
                    | Operator::Group { .. }
                    | Operator::Window { .. }
                    | Operator::Union { .. }
                    | Operator::Apply { .. }
                    | Operator::ApplyWithArguments { .. }
                    | Operator::Distinct { .. }
                    | Operator::PointRead { .. }
                    | Operator::CollectionPointRead {
                        collection: CollectionSource::Relation { .. }
                            | CollectionSource::Binding { .. }
                            | CollectionSource::Field { .. },
                        ..
                    }
                    | Operator::Project { .. }
                    | Operator::Sort { .. }
                    | Operator::FirstRows { .. }
            )
        })
}

/// Whether `op` computes with its operands, or reads only rows that its query
/// declares. Others read a role, the members, an index, an outcome, or an
/// export of the instance that a row refers to.
pub(super) fn computes(op: &Operation) -> bool {
    use Operation::*;
    match op {
        Library { op, .. } => {
            op.is_json() || op.0 < LibraryOpId::TEXT_VERSION.0 && op.member_parts().is_none()
        }
        Constant { .. }
        | Not { .. }
        | BoolEq { .. }
        | NumberArithmetic { .. }
        | IntArithmetic { .. }
        | DecimalArithmetic { .. }
        | NumberCompare { .. }
        | IntCompare { .. }
        | DecimalCompare { .. }
        | NumberNegate { .. }
        | IntNegate { .. }
        | DecimalNegate { .. }
        | Convert { .. }
        | RecordNew { .. }
        | RecordGet { .. }
        | RecordWith { .. }
        | OptionalNone
        | OptionalSome { .. }
        | OptionalIsSome { .. }
        | OptionalGet { .. }
        | UnionNew { .. }
        | UnionTag { .. }
        | UnionGet { .. }
        | EnumEq { .. }
        | ArrayNew { .. }
        | ArrayLen { .. }
        | ArrayGet { .. }
        | ArrayPush { .. }
        | ArraySet { .. }
        | ArraySlice { .. }
        | ArrayConcat { .. }
        | ArrayPop { .. }
        | ArrayShift { .. }
        | ArraySplice { .. }
        | ArrayReverse { .. }
        | ArrayFill { .. }
        | ArraySort { .. }
        | MapNew { .. }
        | MapGet { .. }
        | MapSet { .. }
        | MapHas { .. }
        | MapDelete { .. }
        | MapSize { .. }
        | MapEntries { .. }
        | MapClear { .. }
        | SetNew { .. }
        | SetAdd { .. }
        | SetHas { .. }
        | SetDelete { .. }
        | SetSize { .. }
        | SetValues { .. }
        | SetClear { .. }
        | RefEq { .. }
        | RowGet { .. }
        | RowExists { .. }
        | RowResolve { .. }
        | RowScan { .. }
        | RowSeek { .. }
        | FieldGet { .. }
        | Query { .. }
        | Issue { .. }
        | LocalGet { .. }
        | LocalSet { .. }
        | Block { .. }
        | If { .. }
        | Switch { .. }
        | Loop { .. }
        | Call { .. }
        | Copy { .. }
        | Null => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    /// What decides the events of a `once` in a map over `tasks`. Its argument
    /// is `event`, which can use the names that `before` declares.
    fn once(before: &str, event: &str) -> (ExecutablePlan, Option<Reads>) {
        let source = format!(
            r#"
import {{agent,decode,pattern,handler,once,type InstanceRef,type PatternState,type Default,type Wish}} from "@commonfabric/pattern-language";
type Card={{title:string;items:{{name:string}}[];detail:(q:{{prefix:string}})=>string}};
type Task={{text:string;card?:InstanceRef<Card>}};
interface State {{pinned:InstanceRef<Card>; tasks:Default<Task[],[]>; names:Default<{{name:string}}[],[]>; saved:Default<{{note:string}}[],[]>; offer:Wish<string,"space","label">}}
const save=handler<{{text:string}},State>(({{text}},s)=>{{s.saved.push({{note:text}});}});
export const Tasks=pattern((s:PatternState<State>)=>{{
 const send=save(s);
 return {{send, names:s.names.map(row=>row.name),
 tasks:s.tasks.map(task=>{{
  {before}
  return {{pending:once(send,{event}).pending}};
 }})}};
}});"#
        );
        let response = compile_in_process(&CompileRequest {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), source)].into(),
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
            panic!("{response:?}")
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let rule = plan
            .rules
            .values()
            .find(|r| matches!(r.principal, RulePrincipal::Writer { agent: false, .. }))
            .unwrap();
        let reads = reads(&plan, rule.query);
        (plan, reads)
    }

    #[test]
    fn rows_and_markers_decide_the_events_of_a_rule() {
        let json = "const parsed:{name:string}=JSON.parse(task.text);";
        let item =
            "const item:unknown=JSON.parse(task.text); const read=decode<{name:string}>(item);";
        let run = "const run=agent<{answer:string}>({prompt:[task.text]});";
        for (before, event, agents) in [
            ("", r#"task.text==="fire"?{text:task.text}:undefined"#, 0),
            (json, "{text:parsed.name}", 0),
            (
                item,
                r#"read.status==="fulfilled"?{text:read.value.name}:undefined"#,
                0,
            ),
            (run, "run.result?{text:run.result.answer}:undefined", 1),
        ] {
            let (plan, reads) = once(before, event);
            let reads = reads.unwrap_or_else(|| panic!("{event}"));
            let agent = |r: &&RelationId| {
                plan.rules.get(&RuleId(r.0)).is_some_and(|r| {
                    matches!(r.principal, RulePrincipal::Writer { agent: true, .. })
                })
            };
            assert_eq!(
                reads.relations.iter().filter(agent).count(),
                agents,
                "{event}"
            );
            let markers = reads.relations.iter();
            let markers = markers.filter(|r| plan.rules.contains_key(&RuleId(r.0)));
            assert_eq!(markers.count(), agents + 1, "{event}");
            assert!(!reads.viewer && reads.inputs.is_empty(), "{event}");
        }
    }

    #[test]
    fn a_call_with_any_third_argument_but_the_empty_text_has_a_key() {
        for (arguments, expected) in [
            ("{text:task.text}", true),
            (r#"{text:task.text},"""#, true),
            (r#"{text:task.text},"a""#, false),
            ("{text:task.text},task.text", false),
        ] {
            let (plan, _) = once("", arguments);
            let query = &plan.queries[&plan.rules.values().next().unwrap().query];
            let functions = query.dependencies(&plan).functions;
            assert_eq!(keyless(&plan, functions), Some(expected), "{arguments}");
        }
    }

    #[test]
    fn only_the_queries_that_a_rule_reads_decide_its_events() {
        let (mut plan, _) = once("", "{text:task.text}");
        let writer = |r: &&RuleDef| matches!(r.principal, RulePrincipal::Writer { .. });
        let query = plan.rules.values().find(writer).unwrap().query;
        let mut other = plan.queries[&query].clone();
        other.row_set_mode = RowSetMode::Skip;
        let id = QueryId(plan.queries.keys().map(|id| id.0).max().unwrap() + 1);
        plan.queries.insert(id, other);
        assert!(reads(&plan, query).is_some());
        let function = *plan.queries[&query]
            .dependencies(&plan)
            .functions
            .iter()
            .next()
            .unwrap();
        let effects = &mut plan.functions[function.0 as usize].effects;
        effects.reads.queries.insert(id);
        assert!(reads(&plan, query).is_none());
        plan.queries.get_mut(&id).unwrap().row_set_mode = RowSetMode::Strict;
        assert!(reads(&plan, query).is_some());
        let trigger = plan.queries.get_mut(&query).unwrap();
        trigger.nodes.push(QueryNode {
            row_type: trigger.output.row_type,
            operator: Operator::CollectionPointRead {
                collection: CollectionSource::Query { query: id },
                reference: QueryArgument::Parameter { id: ParameterId(0) },
            },
        });
        assert!(reads(&plan, query).is_none());
    }

    #[test]
    fn a_wish_or_another_instance_can_decide_the_events_of_a_rule() {
        for event in [
            "{text:s.offer}",
            "task.card?{text:task.card.title}:undefined",
            r#"task.card?{text:task.card.detail({prefix:"a"})}:undefined"#,
        ] {
            assert!(once("", event).1.is_none(), "{event}");
        }
        let (plan, reads) = once("", "{text:s.pinned.items.slice(0,2).at(0)?.name??\"\"}");
        let mut contracts = plan.interface.requires.keys();
        assert!(contracts.any(|&id| plan.reads_window(id, None)));
        assert!(reads.is_none());
    }
}
