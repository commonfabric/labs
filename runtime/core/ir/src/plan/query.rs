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
        inputs: BTreeSet<ViewInput>,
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

tagged! {
    Operator {
        0 => Scan { relation: RelationId },
        1 => Input { input: InputId, arguments: BTreeMap<ParameterId, QueryArgument> },
        2 => Lookup { from: QueryEdge, field: FieldId },
        3 => Filter { from: QueryEdge, predicate: FunctionId },
        4 => Map { from: QueryEdge, function: FunctionId, sub_key: Option<FunctionId> },
        5 => Join { left: QueryEdge, right: QueryEdge, on: Vec<JoinKey>, kind: JoinKind },
        6 => Group { from: QueryEdge, key: FunctionId, aggregates: BTreeMap<FieldId, Aggregate> },
        7 => Window { from: QueryEdge, spec: Window },
        8 => Union { sources: Vec<QueryEdge> },
        9 => PerRow { from: QueryEdge, sub_plan: SubPlanUseId },
        10 => PerRowRef { from: QueryEdge, pattern: FieldId, sub_plan: SubPlanUseId },
        11 => Members { from: QueryEdge, interface: InterfaceId },
        12 => Apply { sources: Vec<QueryEdge>, function: FunctionId },
        13 => Distinct { from: QueryEdge, key: FunctionId },
        14 => TextSearch { from: QueryEdge, index: SearchIndexId, text: QueryArgument,
                           mode: TextMatch, prefix: bool },
        15 => Nearest { from: QueryEdge, index: SearchIndexId, target: QueryArgument },
        16 => PointRead { relation: RelationId, reference: QueryArgument },
        17 => CollectionPointRead { collection: CollectionSource, reference: QueryArgument },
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
    }
}

record! {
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
    ElementIdentity {
        0 => Untraced,
        1 => Input { from: NodeId },
        2 => Join { left: NodeId, right: NodeId },
        3 => Group { key: FunctionId },
        4 => Distinct { key: FunctionId },
        5 => SubKey { from: NodeId, key: FunctionId },
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    ViewInput {
        0 => Relation { relation: RelationId },
        1 => ThroughField { field: FieldUse, target: RelationId },
        2 => Binding { input: InputId },
        3 => BindingRelation { input: InputId, relation: RelationId },
        4 => Override { field: FieldUse },
        5 => PolicyPosition,
        6 => GrantPosition,
        7 => Viewer,
        8 => CurrentDate,
        9 => TimeBucket { seconds: u64 },
        10 => NextExpiry { relation: RelationId },
        11 => MirrorPosition { input: InputId },
        12 => Members { collection: CollectionSource, interface: InterfaceId },
        13 => View { view: ViewId },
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
        inputs: BTreeSet<ViewInput>,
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
