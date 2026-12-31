//! Typed query graphs, views, dependencies, and rule declarations.

use super::*;

identifiers!(u32;
    /// Index into a query's dependency-ordered operator list.
    NodeId,
);

record! {
    QueryDef {
        parameters: Vec<Parameter>,
        nodes: Vec<QueryNode>,
        output: QueryEdge,
        viewer_dependent: bool,
        inputs: PlanKeys<ViewInput>,
        identity: ElementIdentity,
        row_set_mode: RowSetMode,
        evaluation: Evaluation,
        guards: Vec<GuardedInput>,
    }
}

record! {
    Parameter {
        id: ParameterId,
        ty: TypeId,
        source: ParameterSource,
    }
}

tagged! {
    ParameterSource {
        0 => Caller,
        1 => Viewer,
        2 => CurrentDate,
        3 => TimeBucket { seconds: u64 },
        4 => Owner,
        5 => Locale,
        6 => TimeZone,
        7 => Input { input: InputId },
    }
}

record! {
    GuardedInput {
        parameter: ParameterId,
        path: Vec<FieldId>,
        consumer: FunctionId,
    }
}

record! {
    QueryEdge {
        node: NodeId,
        row_type: TypeId,
    }
}

record! {
    QueryNode {
        row_type: TypeId,
        operator: Operator,
    }
}

/// What a query reads through the functions and queries that it uses.
pub struct Dependencies {
    /// The fields of the room snapshots.
    pub presence: PlanKeys<FieldUse>,
    /// The functions that the operators call, without the functions that
    /// those call in turn.
    pub functions: PlanKeys<FunctionId>,
    /// The number of entries in the queries that the walk visited and in the
    /// declared reads of the functions, with one for each use of a function.
    pub work: usize,
}

impl QueryDef {
    /// Collects room reads through operators, computed arguments and nested queries.
    pub fn presence_fields(&self, plan: &ExecutablePlan) -> PlanKeys<FieldUse> {
        self.dependencies(plan).presence
    }

    /// Collects the functions and room reads of this query and of each query
    /// that it reads.
    pub fn dependencies(&self, plan: &ExecutablePlan) -> Dependencies {
        self.walk_dependencies(plan, |_, _| {})
    }

    /// Visits this query and the queries that its operators and functions
    /// read. The visitor can add queries named by an input to the same walk.
    pub fn walk_dependencies(
        &self,
        plan: &ExecutablePlan,
        mut visit: impl FnMut(&QueryDef, &mut dyn FnMut(&QueryId)),
    ) -> Dependencies {
        let mut fields = PlanKeys::new();
        let mut work = 0;
        let mut pending = vec![self];
        let mut seen_queries = PlanKeys::new();
        let mut seen = PlanKeys::new();
        let mut functions = Vec::new();
        while let Some(query) = pending.pop() {
            let mut enqueue = |id: &QueryId| {
                if seen_queries.insert(*id)
                    && let Some(def) = plan.queries.get(id)
                {
                    pending.push(def);
                }
            };
            visit(query, &mut enqueue);
            work += query.inputs.len() + query.parameters.len();
            for node in &query.nodes {
                work += 1 + node.operator.entries();
                match &node.operator {
                    Operator::Present { field } => {
                        fields.insert(field.clone());
                    }
                    Operator::Scan { .. }
                    | Operator::Lookup { .. }
                    | Operator::Join { .. }
                    | Operator::Union { .. }
                    | Operator::PerRow { .. }
                    | Operator::PerRowRef { .. }
                    | Operator::Members { .. } => {}
                    Operator::Apply { function, .. }
                    | Operator::Filter {
                        predicate: function,
                        ..
                    }
                    | Operator::Sort {
                        compare: function, ..
                    }
                    | Operator::Distinct { key: function, .. } => functions.push(*function),
                    Operator::Map {
                        function, sub_key, ..
                    } => {
                        functions.push(*function);
                        functions.extend(sub_key.iter().map(|sub| sub.key));
                    }
                    Operator::FirstRows { key, compare, .. } => {
                        functions.push(*key);
                        functions.extend(compare);
                    }
                    Operator::Group {
                        key, aggregates, ..
                    } => {
                        functions.push(*key);
                        for aggregate in aggregates.values() {
                            functions.extend(aggregate.value);
                            functions.extend(aggregate.predicate);
                        }
                    }
                    Operator::Input { arguments, .. } => {
                        functions.extend(arguments.values().filter_map(QueryArgument::computation));
                    }
                    Operator::Window { spec, .. } => {
                        match &spec.anchor {
                            WindowAnchor::Cursor { value } => functions.extend(value.computation()),
                            WindowAnchor::Start | WindowAnchor::End | WindowAnchor::Slice => {}
                        }
                        functions.extend(spec.offset.as_ref().and_then(QueryArgument::computation));
                        functions.extend(spec.count.computation());
                    }
                    Operator::TextSearch { text: arg, .. }
                    | Operator::Nearest { target: arg, .. }
                    | Operator::PointRead { reference: arg, .. } => {
                        functions.extend(arg.computation())
                    }
                    Operator::CollectionPointRead {
                        collection,
                        reference,
                    } => {
                        if let CollectionSource::Query { query } = collection {
                            enqueue(query);
                        }
                        functions.extend(reference.computation());
                    }
                    Operator::ApplyWithArguments {
                        function,
                        arguments,
                        ..
                    }
                    | Operator::Project {
                        function,
                        arguments,
                        ..
                    } => {
                        functions.push(*function);
                        functions.extend(arguments.iter().filter_map(QueryArgument::computation));
                    }
                    Operator::IndexedSearch {
                        sources,
                        target,
                        function,
                        ..
                    } => {
                        functions.push(*function);
                        functions.extend(target.computation());
                        for source in sources {
                            functions.extend(source.project);
                            functions
                                .extend(source.parts.iter().filter_map(QueryArgument::computation));
                        }
                    }
                    Operator::RecomputedSearch {
                        function, target, ..
                    } => {
                        functions.push(*function);
                        functions.extend(target.computation());
                    }
                }
                for function in functions.drain(..) {
                    work += 1;
                    if seen.insert(function)
                        && let Some(def) = plan.functions.get(function.0 as usize)
                    {
                        let reads = &def.effects.reads;
                        work += reads.queries.len()
                            + reads.relations.len()
                            + reads.fields.len()
                            + reads.inputs.len();
                        reads.queries.iter().for_each(&mut enqueue);
                    }
                }
            }
        }
        Dependencies {
            presence: fields,
            functions: seen,
            work,
        }
    }

    pub fn issues(&self, plan: &ExecutablePlan, rule: RuleId) -> bool {
        self.dependencies(plan).functions.iter().any(|id| {
            plan.functions.get(id.0 as usize).is_some_and(|f| {
                f.body
                    .contains_op(|op| matches!(op,Operation::Issue{rule:r,..} if *r==rule))
            })
        })
    }

    /// Whether a caller supplies some of this query's parameters.
    pub fn takes_arguments(&self) -> bool {
        let mut sources = self.parameters.iter().map(|p| &p.source);
        sources.any(|source| *source == ParameterSource::Caller)
    }

    /// The room snapshot is an input to the client stage only.
    pub fn reads_presence(&self) -> bool {
        self.nodes
            .iter()
            .any(|node| matches!(node.operator, Operator::Present { .. }))
    }
}

tagged! {
    Operator {
        0 => Scan { relation: RelationId },
        1 => Input { input: InputId, arguments: PlanTable<ParameterId, QueryArgument> },
        2 => Lookup { [from: QueryEdge] field: FieldId },
        3 => Filter { [from: QueryEdge] predicate: FunctionId },
        4 => Map { [from: QueryEdge] function: FunctionId, sub_key: Option<SubKey> },
        5 => Join { [left: QueryEdge, right: QueryEdge] on: Vec<JoinKey>, kind: JoinKind,
                    site: SiteId },
        6 => Group { [from: QueryEdge] key: FunctionId, aggregates: PlanTable<FieldId, Aggregate>,
                     site: SiteId },
        7 => Window { [from: QueryEdge] spec: Window },
        8 => Union { sources: Vec<QueryEdge> },
        9 => PerRow { [from: QueryEdge] sub_plan: SubPlanUseId },
        10 => PerRowRef { [from: QueryEdge] pattern: FieldId, sub_plan: SubPlanUseId },
        11 => Members { [from: QueryEdge] interface: InterfaceId },
        12 => Apply { sources: Vec<QueryEdge>, function: FunctionId },
        13 => Distinct { [from: QueryEdge] key: FunctionId, site: SiteId },
        14 => TextSearch { [from: QueryEdge] index: SearchIndexId, text: QueryArgument,
                           mode: TextMatch, prefix: bool },
        15 => Nearest { [from: QueryEdge] index: SearchIndexId, target: QueryArgument },
        16 => PointRead { relation: RelationId, reference: QueryArgument },
        17 => CollectionPointRead { collection: CollectionSource, reference: QueryArgument },
        18 => ApplyWithArguments { sources: Vec<QueryEdge>, arguments: Vec<QueryArgument>,
                                   function: FunctionId, site: SiteId },
        19 => IndexedSearch { sources: Vec<IndexedSearchSource>, target: QueryArgument,
                             rows: TypeId, function: FunctionId, site: SiteId },
        21 => Project { [from: QueryEdge] sources: Vec<QueryEdge>, arguments: Vec<QueryArgument>, function: FunctionId, filter: bool, first: bool },
        22 => Sort { [from: QueryEdge] compare: FunctionId },
        // A distinct key in source order, or the first row of each key.
        24 => FirstRows { [from: QueryEdge] key: FunctionId, compare: Option<FunctionId>, site: SiteId },
        23 => Present { field: FieldUse },
        20 => RecomputedSearch { [from: QueryEdge] target: QueryArgument,
                                 function: FunctionId, direction: Direction },
    } operands([const { QueryEdge { node: NodeId(0), row_type: TypeId(0) } }; 2])
}

/// Walks adjacent unions in source order. Each step visits one graph edge
/// so callers can charge for shared subgraphs even when the inputs are empty.
/// A listing boundary consumes the already filtered result.
pub fn union_inputs<'a>(
    nodes: &'a [QueryNode],
    sources: &'a [QueryEdge],
    listing: Option<NodeId>,
) -> impl Iterator<Item = Option<&'a QueryEdge>> {
    let mut stack = vec![sources.iter()];
    std::iter::from_fn(move || {
        loop {
            if let Some(edge) = stack.last_mut()?.next() {
                if Some(edge.node) != listing
                    && let Operator::Union { sources } = &nodes[edge.node.0 as usize].operator
                {
                    stack.push(sources.iter());
                    return Some(None);
                }
                return Some(Some(edge));
            }
            stack.pop();
        }
    })
}

record! {
    IndexedSearchSource {
        from: QueryEdge,
        index: SearchIndexId,
        parts: Vec<QueryArgument>,
        project: Option<FunctionId>,
    }
}

record! {
    /// The key function and permanent identity site for a one-to-many projection.
    SubKey {
        key: FunctionId,
        site: SiteId,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    CollectionSource {
        0 => Relation { relation: RelationId },
        1 => Binding { input: InputId },
        2 => Query { query: QueryId },
        3 => Field { field: FieldUse },
    }
}

tagged! {
    QueryArgument {
        0 => Parameter { id: ParameterId },
        1 => Constant { id: ConstantId },
        2 => Column { field: FieldId },
        3 => Compute { function: FunctionId },
        4 => GuardedParameter { id: ParameterId, path: Vec<FieldId>, available: bool },
        5 => ComputeWithParameter { id: ParameterId, function: FunctionId },
        // One field of the record that `function` returns for the source
        // arrays and the arguments before the first shared one. A projection
        // calls it once, when it reaches its first row.
        6 => Shared { function: FunctionId, field: u32 },
    }
}

impl QueryArgument {
    /// Splits a projection's arguments at the first shared value.
    pub fn split_shared(arguments: &[Self]) -> (&[Self], &[Self]) {
        let fixed = arguments
            .iter()
            .position(|argument| matches!(argument, Self::Shared { .. }))
            .unwrap_or(arguments.len());
        arguments.split_at(fixed)
    }

    /// The function whose results a projection's rows share.
    pub fn shared_function(arguments: &[Self]) -> Option<FunctionId> {
        arguments.iter().find_map(|argument| match argument {
            Self::Shared { function, .. } => Some(*function),
            _ => None,
        })
    }

    /// The function that computes this argument.
    pub fn computation(&self) -> Option<FunctionId> {
        match self {
            Self::Compute { function }
            | Self::ComputeWithParameter { function, .. }
            | Self::Shared { function, .. } => Some(*function),
            Self::Parameter { .. }
            | Self::Constant { .. }
            | Self::Column { .. }
            | Self::GuardedParameter { .. } => None,
        }
    }
}

record! {
    JoinKey {
        left: FieldId,
        right: FieldId,
    }
}

tagged! {
    JoinKind {
        0 => Inner,
        1 => Left { matched: FieldId },
    }
}

record! {
    Aggregate {
        kind: AggregateKind,
        value: Option<FunctionId>,
        predicate: Option<FunctionId>,
        empty: Option<ConstantId>,
    }
}

tagged! {
    AggregateKind {
        0 => Count,
        1 => Sum,
        2 => Min,
        3 => Max,
        4 => Exists,
        5 => Average,
        6 => Collect,
    }
}

record! {
    Window {
        order: Vec<OrderKey>,
        anchor: WindowAnchor,
        direction: Direction,
        offset: Option<QueryArgument>,
        count: QueryArgument,
    }
}

tagged! {
    WindowAnchor {
        0 => Start,
        1 => End,
        2 => Cursor { value: QueryArgument },
        // Offset and count carry the authored start and end bounds.
        3 => Slice,
    }
}

record! {
    /// A column order with absent fields after present values in either direction.
    OrderKey {
        column: OrderColumn,
        direction: Direction,
    }
}

tagged! {
    OrderColumn {
        0 => Field { field: FieldId },
        1 => InputOrder,
        2 => RowIdentity,
    }
}

tagged! {
    Direction {
        0 => Ascending,
        1 => Descending,
    }
}

tagged! {
    TextMatch {
        0 => All,
        1 => Any,
    }
}

tagged! {
    /// How an output element obtains its identity. Derived traces carry the operator's site.
    ElementIdentity {
        0 => Untraced,
        1 => Input { [from: NodeId] },
        2 => Join { [left: NodeId, right: NodeId] site: SiteId },
        3 => Group { [key: FunctionId] site: SiteId },
        4 => Distinct { [key: FunctionId] site: SiteId },
        5 => SubKey { [from: NodeId, key: FunctionId] site: SiteId },
    } operands([0u32; 2])
}

tagged! {
    #[derive(Ord, PartialOrd)]
    ViewInput {
        0 => Relation { [relation: RelationId] },
        1 => ThroughField { field: FieldUse, target: RelationId },
        2 => Binding { [input: InputId] },
        3 => BindingRelation { [input: InputId, relation: RelationId] },
        4 => Override { field: FieldUse },
        5 => PolicyPosition,
        6 => GrantPosition,
        7 => Viewer,
        8 => CurrentDate,
        9 => TimeBucket { seconds: u64 },
        10 => NextExpiry { [relation: RelationId] },
        11 => MirrorPosition { [input: InputId] },
        12 => Members { collection: CollectionSource, interface: InterfaceId },
        13 => View { [view: ViewId] },
    } operands([0u32; 2])
}

/// The shortest time bucket that a view may read, and the shortest freshness
/// interval of a request, in seconds (LANG-47, EFFECT-27).
pub const MIN_PERIOD_SECONDS: u64 = 60;

impl ViewInput {
    /// The length in seconds of the date or time bucket that this input reads.
    pub fn period(&self) -> Option<u64> {
        match self {
            Self::CurrentDate => Some(86_400),
            Self::TimeBucket { seconds } => Some(*seconds).filter(|&seconds| seconds > 0),
            _ => None,
        }
    }
}

tagged! {
    RowSetMode {
        0 => Strict,
        1 => Skip,
    }
}

tagged! {
    Evaluation {
        0 => Recompute,
        1 => Incremental,
    }
}

record! {
    ViewDef {
        query: QueryId,
        row_type: TypeId,
        demand: Demand,
        inputs: PlanKeys<ViewInput>,
        kept: Option<RelationId>,
        template: Option<TemplateId>,
        label: LabelExpr,
    }
}

tagged! {
    Demand {
        0 => Maintained,
        1 => Parked,
        2 => Cold,
    }
}

record! {
    RuleDef {
        query: QueryId,
        trigger: RuleTrigger,
        handler: HandlerId,
        principal: RulePrincipal,
        mode: RuleMode,
        budget: RuleBudget,
    }
}

tagged! {
    RuleTrigger {
        0 => Change,
        1 => Demand { view: ViewId },
        2 => Schedule { schedule: Text },
        3 => Freshness { seconds: u64 },
    }
}

tagged! {
    RulePrincipal {
        0 => InstalledBy,
        1 => InstanceOwner,
        2 => Declared { principal: PolicyAtom },
        3 => Writer { site: SiteId, scope: Scope, output: TypeId, agent: bool, ceiling: Option<PolicyId> },
    }
}

tagged! {
    RuleMode {
        0 => EveryOccurrence,
        1 => LatestState,
    }
}

record! {
    RuleBudget {
        fuel: u64,
        effects: u32,
        interval_seconds: u64,
    }
}

impl Operator {
    /// Counts the entries in the lists of an operator.
    pub fn entries(&self) -> usize {
        match self {
            Self::Input { arguments, .. } => arguments.len(),
            Self::Project {
                sources, arguments, ..
            }
            | Self::ApplyWithArguments {
                sources, arguments, ..
            } => sources.len() + arguments.len(),
            Self::IndexedSearch { sources, .. } => {
                sources.iter().map(|source| 1 + source.parts.len()).sum()
            }
            Self::Join { on, .. } => on.len(),
            Self::Group { aggregates, .. } => aggregates.len(),
            Self::Window { spec, .. } => spec.order.len(),
            Self::Union { sources } | Self::Apply { sources, .. } => sources.len(),
            _ => 0,
        }
    }
}

impl ExecutablePlan {
    pub fn issue_key(&self, ty: TypeId) -> bool {
        let scalar = |ty: TypeId| {
            matches!(
                self.types.get(ty.0 as usize),
                Some(
                    TypeDef::String
                        | TypeDef::Number
                        | TypeDef::Bool
                        | TypeDef::Principal
                        | TypeDef::Int
                        | TypeDef::Enum { .. }
                        | TypeDef::Reference {
                            kind: RefKind::RowRef { .. } | RefKind::Instance { .. }
                        }
                )
            )
        };
        scalar(ty)
            || matches!(self.types.get(ty.0 as usize),Some(TypeDef::Record{fields}) if fields.values().all(|f| !f.optional && scalar(f.ty)))
    }

    /// The column of a response relation that holds the typed response.
    pub const REPLY: FieldId = FieldId(11);

    /// The type an author reads from a demand rule's typed response. An
    /// embedding stores its vector elsewhere and has no such column.
    pub fn reply(&self, rule: RuleId) -> Option<TypeId> {
        matches!(self.rules.get(&rule)?.trigger, RuleTrigger::Demand { .. })
            .then(|| self.relations.get(&RelationId(rule.0)))
            .flatten()?
            .fields
            .get(&Self::REPLY)
            .map(|field| field.ty.ty)
    }

    /// An embedding request binds the text and its digest as query parameters.
    /// The response carries its components in the byte column (SEARCH-33).
    pub fn embedding_sink(&self, rule: RuleId) -> Option<&str> {
        let def = self.rules.get(&rule)?;
        let effect = self.effects.get(&EffectId(rule.0))?;
        if !matches!(def.trigger, RuleTrigger::Demand { .. })
            || !effect.repeatable
            || self.reply(rule).is_some()
        {
            return None;
        }
        let [text, digest] = self.queries.get(&def.query)?.parameters.as_slice() else {
            return None;
        };
        if [text, digest]
            .iter()
            .any(|p| p.source != ParameterSource::Caller)
            || self.types.get(text.ty.0 as usize)? != &TypeDef::String
            || self.types.get(digest.ty.0 as usize)? != &TypeDef::Bytes
        {
            return None;
        }
        std::str::from_utf8(effect.sink.index_key()).ok()
    }

    /// The stored field through which a demand rule reports its result.
    pub fn response_field(&self, rule: RuleId) -> Option<FieldId> {
        self.reply(rule)
            .map(|_| Self::REPLY)
            .or_else(|| self.embedding_sink(rule).map(|_| FieldId(10)))
    }

    pub fn issue_scope_allows(&self, q: &QueryDef, scope: Scope) -> bool {
        let allowed = |s| s == Scope::PerSpace || s == scope;
        let binding = |id: &InputId| {
            self.inputs
                .get(id)
                .and_then(|i| i.scope)
                .is_some_and(allowed)
        };
        let relation = |id: &RelationId| self.relations.get(id).is_some_and(|r| allowed(r.scope));
        let field = |f: &FieldUse| {
            relation(&f.relation)
                && self
                    .interface
                    .field_scopes
                    .get(f)
                    .is_none_or(|s| allowed(*s))
        };
        let mut valid = true;
        let Dependencies {
            presence,
            functions,
            ..
        } = q.walk_dependencies(self, |query, enqueue| {
            let mut collection = |source: &CollectionSource| match source {
                CollectionSource::Relation { relation: r } => relation(r),
                CollectionSource::Binding { input } => binding(input),
                CollectionSource::Field { field: f } => field(f),
                CollectionSource::Query { query } => {
                    enqueue(query);
                    self.queries.contains_key(query)
                }
            };
            valid &= query.nodes.iter().all(|node| match &node.operator {
                Operator::Scan { relation: r } | Operator::PointRead { relation: r, .. } => {
                    relation(r)
                }
                Operator::Input { input, .. } => binding(input),
                Operator::CollectionPointRead { collection: c, .. } => collection(c),
                _ => true,
            });
            valid &= query.parameters.iter().all(|p| match p.source {
                ParameterSource::Input { input } => binding(&input),
                _ => true,
            });
            valid &= query.inputs.iter().all(|i| match i {
                ViewInput::Binding { input } | ViewInput::MirrorPosition { input } => {
                    binding(input)
                }
                ViewInput::BindingRelation { input, relation: r } => binding(input) && relation(r),
                ViewInput::ThroughField { field: f, target } => field(f) && relation(target),
                ViewInput::Override { field: f } => field(f),
                ViewInput::Relation { relation: r } | ViewInput::NextExpiry { relation: r } => {
                    relation(r)
                }
                ViewInput::Members { collection: c, .. } => collection(c),
                ViewInput::View { view } => self
                    .views
                    .get(view)
                    .is_some_and(|v| collection(&CollectionSource::Query { query: v.query })),
                ViewInput::Viewer => scope == Scope::PerUser,
                ViewInput::PolicyPosition
                | ViewInput::GrantPosition
                | ViewInput::CurrentDate
                | ViewInput::TimeBucket { .. } => true,
            });
        });
        valid
            && presence.is_empty()
            && functions.into_iter().all(|id| {
                self.functions.get(id.0 as usize).is_some_and(|f| {
                    let reads = &f.effects.reads;
                    reads.relations.iter().all(relation)
                        && reads.fields.iter().all(field)
                        && reads.inputs.iter().all(binding)
                })
            })
    }

    /// Tests the storage and field contracts of a direct text search.
    pub fn can_index_text(&self, relation: RelationId, fields: &[FieldId]) -> bool {
        let def = &self.relations[&relation];
        def.scope == Scope::PerSpace
            && !fields.is_empty()
            && fields.iter().all(|key| {
                let f = &def.fields[key];
                f.ty.requires_integrity.is_none()
                    && !f.ty.optional
                    && matches!(self.types[f.ty.ty.0 as usize], TypeDef::String)
            })
    }

    /// Recognizes a projection of direct stored columns in search field order.
    pub fn text_columns(&self, key: FunctionId, relation: RelationId) -> Option<Vec<FieldId>> {
        let body = &self.functions.get(key.0 as usize)?.body;
        let (last, reads) = body.instructions.split_last()?;
        let Operation::ArrayNew { elements } = &last.operation else {
            return None;
        };
        if body.parameters.len() != 1
            || reads.len() != elements.len() * 2
            || body.exit
                != (Exit::Return {
                    value: Some(ValueId(body.instructions.len() as u32)),
                })
        {
            return None;
        }
        reads
            .as_chunks::<2>()
            .0
            .iter()
            .zip(elements)
            .enumerate()
            .map(|(i, (pair, slot))| {
                let Operation::RowResolve {
                    relation: r,
                    row: ValueId(0),
                } = pair[0].operation
                else {
                    return None;
                };
                let Operation::RowGet { row, field } = pair[1].operation else {
                    return None;
                };
                (r == relation && row.0 as usize == 2 * i + 1 && slot.0 == row.0 + 1)
                    .then_some(field)
            })
            .collect()
    }

    /// The number of elements of a function that returns an array literal.
    pub fn literal_length(&self, function: FunctionId) -> Option<usize> {
        let body = &self.functions.get(function.0 as usize)?.body;
        let last = body.instructions.last()?;
        let results = body.instructions.iter().filter(|i| i.result.is_some());
        let value = body.parameters.len() + results.count();
        let value = ValueId(value.checked_sub(1)? as u32);
        match &last.operation {
            Operation::ArrayNew { elements }
                if body.exit == Exit::Return { value: Some(value) } =>
            {
                Some(elements.len())
            }
            _ => None,
        }
    }

    /// Lists the columns that a function reads where nothing but the stored
    /// row it is given decides its result (SEARCH-38). Returns nothing for a
    /// function that follows a reference, or that reads another row, the
    /// viewer, the context or a column that needs more than its row to check.
    /// `charge` pays for a number of instructions, or ends the search.
    pub fn row_fields(
        &self,
        function: FunctionId,
        relation: RelationId,
        charge: impl FnMut(usize) -> bool,
    ) -> Option<PlanKeys<FieldId>> {
        let mut reads = RowReads {
            plan: self,
            relation,
            fields: PlanKeys::default(),
            calls: PlanKeys::default(),
            charge,
        };
        reads.call(function, vec![Held::Row])?;
        Some(reads.fields)
    }
}

/// Where a value holds the row that a function was given.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    Nowhere,
    Row,
    /// The fields that hold it, up to `Held::LIMIT` in all.
    Record(Vec<(u32, Held)>),
}

impl Held {
    const LIMIT: usize = 16;

    fn size(&self) -> usize {
        match self {
            Held::Record(fields) => 1 + fields.iter().map(|(_, held)| held.size()).sum::<usize>(),
            _ => 1,
        }
    }

    fn record(fields: Vec<(u32, Held)>) -> Held {
        match Held::Record(fields) {
            Held::Record(fields) if fields.is_empty() => Held::Nowhere,
            record if record.size() > Self::LIMIT => Held::Nowhere,
            record => record,
        }
    }
}

/// Follows a row through a function and the functions that it calls.
struct RowReads<'p, C> {
    plan: &'p ExecutablePlan,
    relation: RelationId,
    fields: PlanKeys<FieldId>,
    calls: PlanKeys<(FunctionId, Vec<Held>)>,
    charge: C,
}

impl<C: FnMut(usize) -> bool> RowReads<'_, C> {
    fn call(&mut self, function: FunctionId, arguments: Vec<Held>) -> Option<()> {
        (self.charge)(1 + arguments.len()).then_some(())?;
        if !self.calls.insert((function, arguments.clone())) {
            return Some(());
        }
        let plan = self.plan;
        self.block(&plan.functions.get(function.0 as usize)?.body, arguments)
    }

    /// `values` describes the values of the block, from its parameters on.
    fn block(&mut self, block: &Block, mut values: Vec<Held>) -> Option<()> {
        use Operation::*;
        (self.charge)(values.len() + block.instructions.len()).then_some(())?;
        for instruction in &block.instructions {
            let held = |id: &ValueId| values.get(id.0 as usize).cloned().unwrap_or(Held::Nowhere);
            let pass = |ids: &[ValueId]| ids.iter().map(held).collect::<Vec<_>>();
            let mut result = Held::Nowhere;
            match &instruction.operation {
                RowResolve { relation, row }
                    if *relation == self.relation && held(row) == Held::Row =>
                {
                    result = Held::Row;
                }
                RowGet { row, field } if held(row) == Held::Row => {
                    let def = self.plan.relations.get(&self.relation)?.fields.get(field)?;
                    // The row holds no value of a field that each session
                    // or each person sets.
                    let column = FieldUse {
                        relation: self.relation,
                        field: *field,
                    };
                    if !matches!(def.storage, StorageClass::Column | StorageClass::Packed)
                        || def.ty.requires_integrity.is_some()
                        || self.plan.interface.field_scopes.contains_key(&column)
                    {
                        return None;
                    }
                    self.fields.insert(*field);
                }
                RecordNew { fields } => {
                    let fields = fields.iter().map(|entry| (entry.field, held(&entry.value)));
                    result = Held::record(fields.filter(|(_, v)| *v != Held::Nowhere).collect());
                }
                RecordGet { record, field } => {
                    if let Held::Record(fields) = held(record) {
                        let found = fields.into_iter().find(|(id, _)| id == field);
                        result = found.map_or(Held::Nowhere, |(_, value)| value);
                    }
                }
                Block { arm } => self.block(&arm.body, pass(&arm.arguments))?,
                If { yes, no, .. } => {
                    self.block(&yes.body, pass(&yes.arguments))?;
                    self.block(&no.body, pass(&no.arguments))?;
                }
                Switch { arms, default, .. } => {
                    for arm in arms.values().chain(default.as_deref()) {
                        self.block(&arm.body, pass(&arm.arguments))?;
                    }
                }
                Loop { initial, body } => self.block(body, pass(initial))?,
                Call {
                    function,
                    arguments,
                } => self.call(*function, pass(arguments))?,
                ArraySort { compare, .. } => self.call(*compare, vec![Held::Nowhere; 2])?,
                operation if operation.uses_operands_only() => {}
                _ => return None,
            }
            if instruction.result.is_some() {
                values.push(result);
            }
        }
        Some(())
    }
}

impl Operator {
    /// Visits dependencies in declaration order without a per-node allocation.
    pub fn visit_inputs<'a>(&'a self, mut visit: impl FnMut(&'a QueryEdge)) {
        match self {
            Operator::Project { from, sources, .. } => {
                visit(from);
                sources.iter().for_each(visit);
            }
            Operator::FirstRows { from, .. }
            | Operator::Sort { from, .. }
            | Operator::Lookup { from, .. }
            | Operator::Filter { from, .. }
            | Operator::Map { from, .. }
            | Operator::Group { from, .. }
            | Operator::Window { from, .. }
            | Operator::Distinct { from, .. }
            | Operator::PerRow { from, .. }
            | Operator::PerRowRef { from, .. }
            | Operator::Members { from, .. }
            | Operator::TextSearch { from, .. }
            | Operator::Nearest { from, .. }
            | Operator::RecomputedSearch { from, .. } => visit(from),
            Operator::Join { left, right, .. } => {
                visit(left);
                visit(right);
            }
            Operator::Union { sources }
            | Operator::Apply { sources, .. }
            | Operator::ApplyWithArguments { sources, .. } => sources.iter().for_each(visit),
            Operator::IndexedSearch { sources, .. } => {
                for source in sources {
                    visit(&source.from);
                }
            }
            _ => {}
        }
    }

    /// Whether this operator takes rows directly from `node`.
    pub fn reads(&self, node: NodeId) -> bool {
        let mut found = false;
        self.visit_inputs(|edge| found |= edge.node == node);
        found
    }
}
