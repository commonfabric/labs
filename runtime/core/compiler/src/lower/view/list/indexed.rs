//! Lowers a text search over filters and maps of a stored collection to a read
//! of the collection's index (SEARCH-38, SEARCH-39). The index holds the words
//! that the search would find in each row, so every stage has to depend on its
//! row alone, or compare one value of the row with a parameter.

use super::*;
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;

/// Why a search reads its whole input instead (SEARCH-40).
type Reason = &'static str;
type Indexed<T> = std::result::Result<T, Reason>;

const MAX_STAGES: usize = 32;

const COMPUTED: Reason = "its result is an operand of a larger computation";
const SOURCE: Reason = "its input is not a collection that this pattern stores for the whole space";
const COLUMN: Reason = "a searched field has an integrity requirement";
const SKIP: Reason = "its input leaves out rows with `listWithSkip`";
const WINDOW: Reason = "its input is sorted or sliced before the search";
const UNION: Reason = "its input joins several collections";
const FLAT: Reason = "its input can have several elements for one row";
const STAGES: Reason = "its input has more than 32 filters and maps";
const FILTER: Reason = "a filter of its input is not made of tests of the row alone and \
                        comparisons by `===` of a value of the row with an input, joined by `&&`";
const ORDER: Reason = "a test that can fail follows a comparison with an input in a filter";
const MAP: Reason = "a `map` of its input reads more than its own row";
const FIELDS: Reason = "`fields` does not return an array literal computed from the row alone";
const TARGET: Reason = "its query is not an input or a literal";

fn recomputes(reason: Reason) -> String {
    format!("Text search recomputes its input collection: {reason}.")
}

/// Why an array method other than `filter` and `map` keeps a search from the
/// index.
fn unindexed(method: &str) -> Reason {
    match method {
        "flatMap" | "flat" => FLAT,
        "concat" => UNION,
        "slice" | "toSorted" | "toReversed" => WINDOW,
        _ => SOURCE,
    }
}

/// A stage between the collection and the search.
#[derive(Clone, Copy)]
enum Stage<'a> {
    Map(&'a Expression<'a>),
    /// One of the terms that a filter's callback joins by `&&`.
    Term(Body<'a>, &'a Expression<'a>),
    /// Tests that an optional value of the row is present.
    Present(Body<'a>, &'a Expression<'a>),
}

fn maps<'a>(stages: &[Stage<'a>]) -> Vec<Stage<'a>> {
    let map = |stage: &&Stage| matches!(stage, Stage::Map(_));
    stages.iter().filter(map).copied().collect()
}

/// The parts of the plan that a failed attempt to use an index has to restore.
struct Checkpoint {
    plan: ExecutablePlan,
    sinks: usize,
    notices: usize,
    active: Set<Key>,
    loop_assignments: Option<LoopAssignments>,
}

impl<'a> Lower<'a, '_> {
    /// Reports whether a search reads columns of a collection as it is stored.
    pub(super) fn searches_columns(
        &self,
        file: &str,
        search: &'a CallExpression<'a>,
        rows: &'a Expression<'a>,
    ) -> bool {
        let fields = search.arguments.get(2).and_then(Argument::as_expression);
        let fields = fields.and_then(|options| match options.get_inner_expression() {
            Expression::ObjectExpression(options) => {
                options
                    .properties
                    .iter()
                    .find_map(|property| match property {
                        ObjectPropertyKind::ObjectProperty(p)
                            if p.key.static_name().is_some_and(|name| name == "fields") =>
                        {
                            self.direct_key(file, &p.value)
                        }
                        _ => None,
                    })
            }
            _ => None,
        });
        matches!(fields, Some(Expression::ArrayExpression(_)))
            && !matches!(
                self.list_initializer(file, rows),
                Expression::CallExpression(_) | Expression::ArrayExpression(_)
            )
    }

    /// Finds the source of the stages before a search that can run in its
    /// query, with an index or not.
    pub(super) fn searched_collection(
        &self,
        file: &str,
        rows: &'a Expression<'a>,
    ) -> &'a Expression<'a> {
        let mut source = rows;
        for _ in 0..MAX_STAGES {
            let Expression::CallExpression(call) = self.list_initializer(file, source) else {
                break;
            };
            let method = match self.graph.operation(file, call) {
                Ok(Ty::Method(_, name)) => name.as_str(),
                _ => break,
            };
            let Some(member) = call.callee.as_member_expression() else {
                break;
            };
            let kept = match method {
                "filter" | "map" => Self::row_callback(call).is_some(),
                "toSorted" | "slice" | "toReversed" => true,
                _ => false,
            };
            if !kept {
                break;
            }
            source = member.object();
        }
        source
    }

    /// Tells the author why a search over a collection inside a function reads
    /// all of its input (SEARCH-40). A search over another array gives no
    /// notice.
    pub(in crate::lower) fn snapshot_search(
        &mut self,
        f: &Frame,
        search: &'a CallExpression<'a>,
        rows: &'a Expression<'a>,
    ) {
        let mut reason = COMPUTED;
        let mut source = rows;
        for _ in 0..MAX_STAGES {
            let call = match self.list_initializer(&f.file, source) {
                Expression::CallExpression(call) => call,
                Expression::ArrayExpression(array) => {
                    let Some(ArrayExpressionElement::SpreadElement(first)) = array.elements.first()
                    else {
                        return;
                    };
                    reason = UNION;
                    source = &first.argument;
                    continue;
                }
                other => {
                    source = other;
                    break;
                }
            };
            let Ok(Ty::Method(_, method)) = self.graph.operation(&f.file, call) else {
                return;
            };
            reason = match method.as_str() {
                "map" | "filter" => reason,
                other => unindexed(other),
            };
            let Some(member) = call.callee.as_member_expression() else {
                return;
            };
            source = member.object();
        }
        let Some(Binding::Field(name)) = self.binding(f, source) else {
            return;
        };
        if self
            .state
            .get(&name)
            .is_none_or(|slot| slot.field.is_some())
        {
            return;
        }
        let message = recomputes(reason);
        let notice = self.graph.error(&f.file, search.span, "VIEW-11", &message);
        // A function can be lowered more than once.
        if !self.notices.iter().any(|n| {
            (&n.file, n.line, n.column, &n.message)
                == (&notice.file, notice.line, notice.column, &notice.message)
        }) {
            self.notice(&f.file, search.span, "VIEW-11", &message);
        }
    }

    /// Declares an index of the columns that a ranker reads from a scan.
    pub(super) fn index_columns(
        &mut self,
        pipe: &Pipeline,
        from: &QueryEdge,
        ranker: FunctionId,
        site: SiteId,
        index: SearchIndexId,
    ) -> Indexed<()> {
        let Operator::Scan { relation } = pipe.nodes[from.node.0 as usize].operator else {
            return Err(SOURCE);
        };
        if self.plan.relations[&relation].scope != Scope::PerSpace {
            return Err(SOURCE);
        }
        if pipe.skip.is_some() {
            return Err(SKIP);
        }
        let rank = &self.plan.functions[ranker.0 as usize];
        let spec = rank
            .body
            .instructions
            .iter()
            .find_map(|i| match &i.operation {
                Operation::SearchRanks { spec, .. } => Some(spec),
                _ => None,
            });
        let key = rank.calls.first();
        let columns = key.and_then(|&key| self.plan.text_columns(key, relation));
        let (Some(columns), Some(SearchSpec::Text { weights, .. })) = (columns, spec) else {
            return Err(FIELDS);
        };
        if weights.as_ref().is_some_and(|w| w.len() != columns.len()) {
            return Err(FIELDS);
        }
        if !self.plan.can_index_text(relation, &columns) {
            return Err(COLUMN);
        }
        let weight = |i: usize| weights.as_ref().map_or(Number::new(1.0), |w| w[i]);
        let fields = columns
            .into_iter()
            .enumerate()
            .map(|(i, column)| TextSearchField {
                column,
                weight: weight(i),
            })
            .collect();
        let relation = self.plan.relations.get_mut(&relation).ok_or(SOURCE)?;
        relation.indexes.insert(
            index,
            IndexDef::Text {
                site,
                fields,
                filter: None,
            },
        );
        Ok(())
    }

    /// Records what the search reads, and tells the author (VIEW-11).
    pub(super) fn search_cost(
        &mut self,
        file: &str,
        span: Span,
        site: SiteId,
        relations: PlanKeys<RelationId>,
        read: Indexed<()>,
    ) {
        let indexed = read.is_ok();
        let mut cost = work(if indexed {
            Default::default()
        } else {
            relations.clone()
        });
        cost.rows_returned = true;
        let interface = &mut self.plan.interface;
        interface.relation_work_sites.insert(site, cost);
        interface
            .collection_read_sites
            .insert(site, CollectionRead::TextSearch { relations, indexed });
        let message = match read {
            Ok(()) => "Text search reads matching postings and window rows. It scores up to \
                       10,000 recent matches plus rare-word matches in any mode and returns up \
                       to 1,000 rows."
                .to_owned(),
            Err(reason) => recomputes(reason),
        };
        self.notice(file, span, "VIEW-11", &message);
    }

    /// Reads a search over filters and maps from an index where its input
    /// allows that.
    pub(super) fn indexed_search(
        &mut self,
        pipe: &mut Pipeline,
        search: &'a CallExpression<'a>,
        index: SearchIndexId,
        site: SiteId,
    ) -> Result<Indexed<(QueryEdge, RelationId)>> {
        let file = self.projection.as_ref().unwrap().base.file.clone();
        self.graph
            .budget
            .charge(&file, 64 * (1 + self.plan.functions.len()))?;
        let before = Checkpoint {
            plan: self.plan.clone(),
            sinks: self.sinks.len(),
            notices: self.notices.len(),
            active: self.active.clone(),
            loop_assignments: self.loop_assignments.clone(),
        };
        let input = pipe.clone();
        let read = self.read_index(pipe, search, index, site);
        if read.is_err() {
            // Interned types keep their identifiers, since the tables of names
            // and variants refer to them.
            let types = std::mem::take(&mut self.plan.types);
            self.plan = before.plan;
            self.plan.types = types;
            let functions = self.plan.functions.len();
            self.operations.retain(|id, _| (id.0 as usize) < functions);
            self.sinks.truncate(before.sinks);
            self.notices.truncate(before.notices);
            self.active = before.active;
            self.loop_assignments = before.loop_assignments;
            *pipe = input;
        }
        Ok(read)
    }

    fn read_index(
        &mut self,
        pipe: &mut Pipeline,
        search: &'a CallExpression<'a>,
        index: SearchIndexId,
        site: SiteId,
    ) -> Indexed<(QueryEdge, RelationId)> {
        let file = self.projection.as_ref().unwrap().base.file.clone();
        let argument = |i: usize| search.arguments.get(i).and_then(Argument::as_expression);
        let (Some(rows), Some(target)) = (argument(0), argument(1)) else {
            return Err(SOURCE);
        };
        let (stages, source) = self.search_stages(pipe, &file, rows)?;
        let from = self
            .list_source(pipe, source, source.span(), 0)
            .map_err(|_| SOURCE)?;
        let Operator::Scan { relation } = pipe.nodes[from.node.0 as usize].operator else {
            return Err(SOURCE);
        };
        if self.plan.relations[&relation].scope != Scope::PerSpace {
            return Err(SOURCE);
        }
        if pipe.skip.is_some() {
            return Err(SKIP);
        }
        let row = (relation, from.row_type);

        // Divide the terms of the filters into tests of the row alone and
        // comparisons of one of its values with a parameter.
        let mut tests = Vec::new();
        let (mut parts, mut values) = (Vec::new(), Vec::new());
        for (at, &stage) in stages.iter().enumerate() {
            let Stage::Term(callback, test) = stage else {
                tests.push(stage);
                continue;
            };
            let Some((value, argument, ty)) = self.comparison(pipe, test) else {
                // The filter tests this term only where the comparisons before
                // it hold. The index tests it for every row.
                if !parts.is_empty() {
                    let alone = [maps(&stages[..at]), vec![stage]].concat();
                    let function =
                        self.row_function(pipe, &file, row, FILTER, |this, f, item| {
                            this.all(f, item, &alone)
                        })?;
                    if can_fail(&self.plan, function) {
                        return Err(ORDER);
                    }
                }
                tests.push(stage);
                continue;
            };
            let before = maps(&stages[..at]);
            let mut optional = false;
            let part = self.row_function(pipe, &file, row, FILTER, |this, f, item| {
                let item = this.mapped(f, item, &before)?;
                this.enter_callback(f, callback, item)?;
                let mut value = this.expr(f, value)?;
                if value.ty != ty
                    && let TypeDef::Optional { .. } = this.plan.types[value.ty.0 as usize]
                {
                    optional = true;
                    value = this.present(f, value)?;
                }
                if value.ty == ty {
                    Ok(value)
                } else {
                    this.widen_enum(f, value)
                }
            })?;
            if self.function_result(part) != ty || !self.equality_key(ty) {
                return Err(FILTER);
            }
            if optional {
                tests.push(Stage::Present(callback, value));
            }
            parts.push(part);
            values.push(argument);
        }
        let last = tests.iter().rposition(|t| !matches!(t, Stage::Map(_)));
        tests.truncate(last.map_or(0, |at| at + 1));
        let filter = if tests.is_empty() {
            None
        } else {
            let all = |this: &mut Self, f: &mut Frame, item| this.all(f, item, &tests);
            Some(self.row_function(pipe, &file, row, FILTER, all)?)
        };
        let maps = maps(&stages);
        let project = if maps.is_empty() {
            None
        } else {
            let mapped = |this: &mut Self, f: &mut Frame, item| this.mapped(f, item, &maps);
            Some(self.row_function(pipe, &file, row, MAP, mapped)?)
        };

        let mut ranker = self.frame(&file, true);
        let (fields, _, spec) = self.search_spec(&ranker, search).map_err(|_| FIELDS)?;
        let key = self.row_function(pipe, &file, row, FIELDS, |this, f, item| {
            let item = this.mapped(f, item, &maps)?;
            this.callback_value(f, fields, item)
        })?;
        let width = self.plan.literal_length(key).ok_or(FIELDS)?;
        if let SearchSpec::Text {
            weights: Some(weights),
            ..
        } = &spec
            && weights.len() != width
        {
            return Err(FIELDS);
        }

        // The ranker gets the fields of each row from the index.
        let element = project.map_or(from.row_type, |id| self.function_result(id));
        let keys = self.function_result(key);
        let rows = ranker.param(self.ty(TypeDef::Array { element }));
        let keys = ranker.param(self.ty(TypeDef::Array { element: keys }));
        let text = ranker.param(self.ty(TypeDef::String));
        let target = self.list_argument(pipe, target).map_err(|_| TARGET)?;
        let (ranks, hit) = self
            .rank(&mut ranker, search, rows, text, Ranker::Index(keys))
            .map_err(|_| FIELDS)?;
        pipe.trace.extend(ranks.trace);
        ranker.block.exit = Exit::Return {
            value: Some(ranks.id),
        };
        let function = self.finish(ranker, ranks.ty, false).map_err(|_| FIELDS)?;
        let relations = &mut self.plan.relations;
        relations.get_mut(&relation).ok_or(SOURCE)?.indexes.insert(
            index,
            IndexDef::Search {
                site,
                key,
                filter,
                parts,
                spec,
            },
        );
        let edge = pipe.add(
            hit,
            Operator::IndexedSearch {
                sources: vec![IndexedSearchSource {
                    from,
                    index,
                    parts: values,
                    project,
                }],
                target,
                rows: element,
                function,
                site,
            },
        );
        Ok((edge, relation))
    }

    /// Lists the filters and maps before the search in the order in which they
    /// run, and the collection they start from.
    fn search_stages(
        &mut self,
        pipe: &mut Pipeline,
        file: &str,
        rows: &'a Expression<'a>,
    ) -> Indexed<(Vec<Stage<'a>>, &'a Expression<'a>)> {
        let mut stages = Vec::new();
        let mut source = rows;
        loop {
            source = self.replay_initializer(pipe, source).map_err(|_| SOURCE)?;
            let call = match source {
                Expression::CallExpression(call) => call,
                Expression::ArrayExpression(_) => return Err(UNION),
                _ => {
                    stages.reverse();
                    return Ok((stages, source));
                }
            };
            let name = match self.graph.operation(file, call) {
                Ok(Ty::Method(_, name)) => name.as_str(),
                Ok(Ty::Author(name)) if name == "listWithSkip" => return Err(SKIP),
                _ => return Err(SOURCE),
            };
            let callback = Self::row_callback(call);
            match (name, callback) {
                ("map", Some(_)) => {
                    let callback = call.arguments[0].as_expression().ok_or(MAP)?;
                    stages.push(Stage::Map(callback));
                }
                ("filter", Some(body)) => {
                    // The stages are collected from the last to the first.
                    let mut terms = vec![body.returned().ok_or(FILTER)?.get_inner_expression()];
                    while let Some(term) = terms.pop() {
                        if let Expression::LogicalExpression(and) = term
                            && and.operator.as_str() == "&&"
                        {
                            terms.push(and.left.get_inner_expression());
                            terms.push(and.right.get_inner_expression());
                        } else {
                            stages.push(Stage::Term(body, term));
                        }
                        if stages.len() + terms.len() > MAX_STAGES {
                            return Err(STAGES);
                        }
                    }
                }
                ("map", None) => return Err(MAP),
                ("filter", None) => return Err(FILTER),
                (other, _) => return Err(unindexed(other)),
            }
            if stages.len() > MAX_STAGES {
                return Err(STAGES);
            }
            source = call.callee.as_member_expression().ok_or(SOURCE)?.object();
        }
    }

    /// Recognizes a comparison of a value with a parameter, and gives the
    /// value, the parameter and its type. A comparison with a constant is a
    /// test of the row alone.
    fn comparison(
        &mut self,
        pipe: &mut Pipeline,
        test: &'a Expression<'a>,
    ) -> Option<(&'a Expression<'a>, QueryArgument, TypeId)> {
        let Expression::BinaryExpression(test) = test else {
            return None;
        };
        if test.operator.as_str() != "===" {
            return None;
        }
        for (value, parameter) in [(&test.left, &test.right), (&test.right, &test.left)] {
            let mut attempt = pipe.clone();
            if let Ok(QueryArgument::Parameter { id }) = self.list_argument(&mut attempt, parameter)
            {
                *pipe = attempt;
                let ty = pipe.parameters.iter().find(|p| p.id == id)?.ty;
                return Some((value, QueryArgument::Parameter { id }, ty));
            }
        }
        None
    }

    /// Lowers a function of the stored row, and refuses one that reads more.
    fn row_function(
        &mut self,
        pipe: &mut Pipeline,
        file: &str,
        (relation, ty): (RelationId, TypeId),
        reason: Reason,
        lower: impl FnOnce(&mut Self, &mut Frame, Value) -> Result<Value>,
    ) -> Indexed<FunctionId> {
        // The frame has no name from the pattern, so an expression that reads
        // the state, the viewer or the context does not lower.
        let mut f = self.frame(file, true);
        let row = f.param(ty);
        let value = lower(self, &mut f, row).map_err(|_| reason)?;
        pipe.trace.extend(value.trace);
        pipe.trace.extend(f.branch.iter().cloned());
        f.block.exit = Exit::Return {
            value: Some(value.id),
        };
        compact_block(&self.plan.functions, &mut f.block, Some(ValueId(0))).map_err(|_| reason)?;
        let function = self.finish(f, value.ty, false).map_err(|_| reason)?;
        let budget = &mut *self.graph.budget;
        let charge = |work| budget.charge(file, work).is_ok();
        match self.plan.row_fields(function, relation, charge) {
            Some(_) => Ok(function),
            None => Err(reason),
        }
    }

    fn enter_callback(&mut self, f: &mut Frame, body: Body<'a>, item: Value) -> Result<()> {
        self.bind_callback(f, body, &[item])?;
        for statement in &body.body.statements[..body.body.statements.len() - 1] {
            self.statement(f, statement)?;
        }
        Ok(())
    }

    /// Applies the maps to the row in turn.
    fn mapped(&mut self, f: &mut Frame, row: Value, stages: &[Stage<'a>]) -> Result<Value> {
        let mut item = row;
        for stage in stages {
            if let Stage::Map(callback) = *stage {
                item = self.callback_value(f, callback, item)?;
            }
        }
        Ok(item)
    }

    /// Computes whether every test holds, up to the first that does not.
    fn all(&mut self, f: &mut Frame, item: Value, stages: &[Stage<'a>]) -> Result<Value> {
        let boolean = self.ty(TypeDef::Bool);
        let Some((stage, rest)) = stages.split_first() else {
            return Ok(self.literal(f, TypeDef::Bool, Literal::Bool { value: true }));
        };
        let holds = match *stage {
            Stage::Map(callback) => {
                let item = self.callback_value(f, callback, item)?;
                return self.all(f, item, rest);
            }
            Stage::Term(callback, test) => {
                self.enter_callback(f, callback, item.clone())?;
                let value = self.expr(f, test)?;
                self.truthy(f, value)?
            }
            Stage::Present(callback, value) => {
                self.enter_callback(f, callback, item.clone())?;
                let value = self.expr(f, value)?;
                let present = Operation::OptionalIsSome { value: value.id };
                f.push(boolean, present, value.trace)
            }
        };
        if rest.is_empty() {
            return Ok(holds);
        }
        let mut yes = self.branch_frame(f, 1)?;
        yes.branch.extend(holds.trace.iter().cloned());
        let value = self.all(&mut yes, item, rest)?;
        let mut no = self.branch_frame(f, 0)?;
        let fails = self.literal(&mut no, TypeDef::Bool, Literal::Bool { value: false });
        let mut trace = holds.trace;
        trace.extend(value.trace);
        Ok(f.push(
            boolean,
            Operation::If {
                condition: holds.id,
                yes: Box::new(yes.arm(boolean, Some(value.id))),
                no: Box::new(no.arm(boolean, Some(fails.id))),
            },
            trace,
        ))
    }

    fn function_result(&self, function: FunctionId) -> TypeId {
        let signature = self.plan.functions[function.0 as usize].signature;
        match self.plan.types[signature.0 as usize] {
            TypeDef::Signature { result, .. } => result,
            _ => signature,
        }
    }

    /// Reports whether an index can group rows by values of a type.
    fn equality_key(&self, ty: TypeId) -> bool {
        use TypeDef::*;
        matches!(
            self.plan.types[ty.0 as usize],
            Bool | Int | Number | Decimal { .. } | String | Principal | Enum { .. }
        )
    }
}

/// Reports whether a function can end without a result. A limit does not
/// count, since it ends the search in either form.
fn can_fail(plan: &ExecutablePlan, function: FunctionId) -> bool {
    let block = &plan.functions[function.0 as usize].body;
    block_can_fail(plan, block, vec![false; block.parameters.len()])
}

/// `some` marks the values of the block that are present optionals.
fn block_can_fail(plan: &ExecutablePlan, block: &Block, mut some: Vec<bool>) -> bool {
    use Operation::*;
    if matches!(block.exit, Exit::Fault { .. } | Exit::InvalidValue) {
        return true;
    }
    let mut present = Map::new();
    for instruction in &block.instructions {
        let passed = |arm: &Arm, tested: Option<ValueId>| {
            let known = |v: &ValueId| some[v.0 as usize] || Some(*v) == tested;
            arm.arguments.iter().map(known).collect()
        };
        let fails = match &instruction.operation {
            Constant { .. }
            | Not { .. }
            | BoolEq { .. }
            | NumberArithmetic { .. }
            | NumberCompare { .. }
            | NumberNegate { .. }
            | IntCompare { .. }
            | DecimalCompare { .. }
            | RecordNew { .. }
            | RecordGet { .. }
            | RecordWith { .. }
            | OptionalNone
            | OptionalSome { .. }
            | OptionalIsSome { .. }
            | UnionNew { .. }
            | UnionTag { .. }
            | EnumEq { .. }
            | ArrayNew { .. }
            | ArrayLen { .. }
            | MapHas { .. }
            | SetHas { .. }
            | RefEq { .. }
            | LocalGet { .. }
            | LocalSet { .. }
            | RowResolve { .. }
            | RowGet { .. } => false,
            OptionalGet { value } => !some[value.0 as usize],
            ArrayGet { out_of_range, .. } => *out_of_range == OutOfRange::Fault,
            Block { arm } => block_can_fail(plan, &arm.body, passed(arm, None)),
            If { condition, yes, no } => {
                block_can_fail(
                    plan,
                    &yes.body,
                    passed(yes, present.get(condition).copied()),
                ) || block_can_fail(plan, &no.body, passed(no, None))
            }
            Call { function, .. } => can_fail(plan, *function),
            Library { op, .. } => !infallible(*op),
            _ => true,
        };
        if fails {
            return true;
        }
        if instruction.result.is_some() {
            if let OptionalIsSome { value } = instruction.operation {
                present.insert(ValueId(some.len() as u32), value);
            }
            some.push(matches!(instruction.operation, OptionalSome { .. }));
        }
    }
    false
}

/// Library operations that give a result for every argument.
fn infallible(op: LibraryOpId) -> bool {
    [
        Op::StringLength,
        Op::StringConcat,
        Op::StringCharAt,
        Op::StringIndex,
        Op::StringAt,
        Op::StringSlice,
        Op::StringSubstring,
        Op::StringIndexOf,
        Op::StringLastIndexOf,
        Op::StringIncludes,
        Op::StringStartsWith,
        Op::StringEndsWith,
        Op::StringTrim,
        Op::StringTrimStart,
        Op::StringTrimEnd,
        Op::StringLowerCase,
        Op::StringUpperCase,
        Op::StringLess,
        Op::StringGreater,
        Op::NumberConvert,
        Op::NumberToString,
    ]
    .iter()
    .any(|&known| LibraryOpId(known as u32) == op)
}
