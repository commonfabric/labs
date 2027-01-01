//! Query edge types, operator signatures, and invalidation dependencies.

use super::{reasons::*, *};
use schema::Fields;

/// Compares all operator fields except node numbers. Each corresponding
/// edge contributes a pair of nodes to the same identity walk.
fn corresponding(
    consumer: &Operator,
    producer: &Operator,
    pending: &mut Vec<(NodeId, NodeId)>,
) -> bool {
    fn edge(a: &QueryEdge, b: &QueryEdge, pending: &mut Vec<(NodeId, NodeId)>) -> bool {
        pending.push((a.node, b.node));
        a.row_type == b.row_type
    }

    fn edges(a: &[QueryEdge], b: &[QueryEdge], pending: &mut Vec<(NodeId, NodeId)>) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| edge(a, b, pending))
    }

    fn indexed(
        a: &[IndexedSearchSource],
        b: &[IndexedSearchSource],
        pending: &mut Vec<(NodeId, NodeId)>,
    ) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                let IndexedSearchSource {
                    from,
                    index,
                    parts,
                    project,
                } = a;
                edge(from, &b.from, pending)
                    && *index == b.index
                    && *parts == b.parts
                    && *project == b.project
            })
    }

    macro_rules! field {
        ($a:ident, $b:ident) => {
            $a == $b
        };
        ($a:ident, $b:ident, $check:ident) => {
            $check($a, $b, pending)
        };
    }

    // Exhaustive patterns make new variants and fields a compile-time decision.
    macro_rules! compare {
        ($($case:ident { $($name:ident $(: $check:ident)?),+ }),+ $(,)?) => {
            match consumer {
                $(Operator::$case { $($name),+ } => {
                    $(({
                        let Operator::$case { $name: other, .. } = producer else {
                            return false;
                        };
                        field!($name, other $(, $check)?)
                    }))&&+
                }),+
            }
        };
    }

    compare! {
        Scan { relation },
        Present { field },
        Input { input, arguments },
        Lookup { from: edge, field },
        Filter { from: edge, predicate },
        Map { from: edge, function, sub_key },
        Join { left: edge, right: edge, on, kind, site },
        Group { from: edge, key, aggregates, site },
        Window { from: edge, spec },
        Union { sources: edges },
        PerRow { from: edge, sub_plan },
        PerRowRef { from: edge, pattern, sub_plan },
        Members { from: edge, interface },
        Apply { sources: edges, function },
        FirstRows { from: edge, key, compare, site },
        Distinct { from: edge, key, site },
        TextSearch { from: edge, index, text, mode, prefix },
        Nearest { from: edge, index, target },
        PointRead { relation, reference },
        CollectionPointRead { collection, reference },
        ApplyWithArguments { sources: edges, arguments, function, site },
        IndexedSearch { sources: indexed, target, rows, function, site },
        Project { from: edge, sources: edges, arguments, function, filter, first },
        Sort { from: edge, compare },
        RecomputedSearch { from: edge, target, function, direction },
    }
}

/// Both directions of a node correspondence. Each walk has a fresh
/// generation so visiting a short trace only costs the nodes it reaches.
#[derive(Default)]
pub(super) struct Correspondence {
    generation: usize,
    mapping: Vec<(usize, NodeId)>,
    used: Vec<usize>,
}

impl Schema<'_> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn queries_and_views(&self) -> Check {
        for &id in &self.plan.interface.listing_relations {
            require(self.relation(id)?.allow_skip, QueryRowSetMode)?;
        }
        let mut trace = Correspondence::default();
        let mut role_queries = PlanSet::new();
        for (&id, query) in &self.plan.queries {
            self.role_query.set(false);
            if query.row_set_mode == RowSetMode::Skip
                && !self.plan.interface.listing_reads.contains_key(&id)
            {
                for input in &query.inputs {
                    if let ViewInput::Relation { relation }
                    | ViewInput::ThroughField {
                        target: relation, ..
                    }
                    | ViewInput::BindingRelation { relation, .. } = input
                    {
                        require(
                            !self.plan.interface.listing_relations.contains(relation),
                            QueryRowSetMode,
                        )?;
                    }
                }
            }
            self.parameters(&query.parameters)?;
            let check = QueryCheck {
                schema: self,
                query,
            };
            check.dependencies()?;
            let mut sources = Vec::with_capacity(query.nodes.len());
            let mut identities = Vec::with_capacity(query.nodes.len());
            for (index, node) in query.nodes.iter().enumerate() {
                self.storable(node.row_type)?;
                check.operator(index, node, &identities, &mut trace)?;
                if query.evaluation == Evaluation::Incremental {
                    check.incremental(id, &sources, &node.operator)?;
                }
                let source = match &node.operator {
                    Operator::Scan { relation } => Some(*relation),
                    Operator::Filter { from, .. } | Operator::Window { from, .. } => {
                        sources[from.node.0 as usize]
                    }
                    _ => None,
                };
                sources.push(source);
                identities.push(check.trace_identity(
                    NodeId(index as u32),
                    &node.operator,
                    &identities,
                )?);
            }
            check.edge(&query.output, query.nodes.len())?;
            check.identity(&query.identity)?;
            for guard in &query.guards {
                let ty = check.parameter_path(guard.parameter, &guard.path)?;
                let (parameters, _) = self.pure(guard.consumer)?;
                require(parameters.iter().any(|p| *p == ty
                    || matches!(self.ty(*p), Ok(TypeDef::Available { value }) if *value == ty)),
                    FunctionSignature)?;
                check.function_dependencies(guard.consumer)?;
            }
            if self.role_query.get() {
                role_queries.insert(id);
            }
        }
        if !role_queries.is_empty() {
            for rule in self.plan.rules.values() {
                require(!role_queries.contains(&rule.query), InvalidRule)?;
            }
            for handler in self.plan.handlers.values() {
                require(
                    handler
                        .effects
                        .reads
                        .queries
                        .iter()
                        .all(|id| !role_queries.contains(id)),
                    InvalidBinding,
                )?;
            }
        }
        for (&id, view) in &self.plan.views {
            let query = self.query(view.query)?;
            require(query.output.row_type == view.row_type, ViewType)?;
            require(query.inputs.is_subset(&view.inputs), UndeclaredQueryInput)?;
            for input in &view.inputs {
                self.view_input(input)?;
            }
            if let Some(kept) = view.kept {
                self.durable_query(view.query)?;
                require(self.relation(kept)?.row_type == view.row_type, ViewType)?;
            }
            if let Some(template) = view.template {
                let template = self.template(template)?;
                self.view(template.view)?;
                require(template.view == id, InvalidTemplate)?;
            }
        }
        Ok(())
    }

    pub fn collection_type(&self, source: &CollectionSource) -> Check<TypeId> {
        let kind = match source {
            CollectionSource::Relation { relation } => {
                return Ok(self.relation(*relation)?.row_type);
            }
            CollectionSource::Query { query } => return Ok(self.query(*query)?.output.row_type),
            CollectionSource::Binding { input } => self.reference(self.input(*input)?.ty)?,
            CollectionSource::Field { field } => self.reference(self.field_use(field)?.ty)?,
        };
        match *kind {
            RefKind::Collection { row_type } | RefKind::Output { row_type } => Ok(row_type),
            RefKind::Members { .. } => self.member_row(kind),
            _ => Err(InvalidReferenceKind),
        }
    }

    fn member_row(&self, kind: &RefKind) -> Check<TypeId> {
        let RefKind::Members { interface } = kind else {
            return Err(InvalidReferenceKind);
        };
        let member = TypeDef::Reference {
            kind: RefKind::Instance {
                interface: *interface,
            },
        };
        self.find_type(|ty| *ty == member)
            .map_err(|_| InvalidReferenceKind)
    }

    fn view_input(&self, input: &ViewInput) -> Check {
        match input {
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => {
                self.relation(*relation)?;
            }
            ViewInput::ThroughField { field, target } => {
                let target = self.relation(*target)?.row_type;
                let kind = self.reference(self.field_use(field)?.ty)?;
                require(
                    matches!(kind, RefKind::RowRef { row_type } | RefKind::FieldRef { row_type, .. } | RefKind::Writable { row_type, .. } | RefKind::Collection { row_type } | RefKind::Output { row_type } if *row_type == target),
                    InvalidReferenceKind,
                )?;
            }
            ViewInput::Override { field } => {
                self.field_use(field)?;
            }
            ViewInput::Binding { input } | ViewInput::MirrorPosition { input } => {
                self.input(*input)?;
            }
            ViewInput::BindingRelation { input, relation } => {
                let ty = self.input(*input)?.ty;
                let row = self.relation(*relation)?.row_type;
                require(
                    matches!(self.reference(ty)?, RefKind::RowRef { row_type } | RefKind::FieldRef { row_type, .. } | RefKind::Writable { row_type, .. } | RefKind::Collection { row_type } | RefKind::Output { row_type } if *row_type == row)
                        || matches!(
                            self.reference(ty)?,
                            RefKind::Query { .. } | RefKind::Members { .. }
                        ),
                    InvalidReferenceKind,
                )?;
            }
            ViewInput::Members {
                collection,
                interface,
            } => {
                self.interface(*interface)?;
                require(
                    matches!(self.reference(self.collection_type(collection)?)?, RefKind::Instance { interface: member } if member == interface),
                    InvalidReferenceKind,
                )?;
            }
            ViewInput::View { view } => {
                self.view(*view)?;
            }
            ViewInput::TimeBucket { seconds } => {
                require(*seconds >= MIN_PERIOD_SECONDS, InvalidParameter)?
            }
            ViewInput::PolicyPosition
            | ViewInput::GrantPosition
            | ViewInput::Viewer
            | ViewInput::CurrentDate => {}
        }
        Ok(())
    }

    /// Checks the order of a window.
    pub fn order(&self, row: TypeId, keys: &[OrderKey]) -> Check {
        self.key_columns(row, keys, &|ty| self.ordered(ty))
    }

    /// Checks the key of a declared index. A lookup compares its fields for
    /// equality, so it also accepts values that have no order, and `null`.
    pub fn index_key(&self, row: TypeId, keys: &[OrderKey]) -> Check {
        self.key_columns(row, keys, &|ty| {
            let ty = self.beside_null(ty)?;
            let row = matches!(
                self.ty(ty)?,
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            );
            Ok(row || self.equality_key(ty)?)
        })
    }

    /// Returns the type `T` of a value of type `T | null`, which is a union of
    /// `null` and `T`. Returns any other type unchanged.
    fn beside_null(&self, ty: TypeId) -> Check<TypeId> {
        let TypeDef::Union { cases } = self.ty(ty)? else {
            return Ok(ty);
        };
        let (Some(&null), Some(&value), 2) = (cases.get(&0), cases.get(&1), cases.len()) else {
            return Ok(ty);
        };
        Ok(if *self.ty(null)? == TypeDef::Null {
            value
        } else {
            ty
        })
    }

    fn key_columns(
        &self,
        row: TypeId,
        keys: &[OrderKey],
        accepts: &dyn Fn(TypeId) -> Check<bool>,
    ) -> Check {
        require(
            matches!(
                keys.last().map(|key| &key.column),
                Some(OrderColumn::RowIdentity)
            ),
            QueryOrder,
        )?;
        for key in &keys[..keys.len() - 1] {
            match key.column {
                OrderColumn::Field { field } => {
                    require(accepts(self.row_field(row, field)?.ty)?, QueryOrder)?
                }
                OrderColumn::InputOrder => {}
                OrderColumn::RowIdentity => return Err(QueryOrder),
            }
        }
        Ok(())
    }

    pub(super) fn search_vector_type(&self, ty: TypeId) -> Check<TypeId> {
        let ty = match self.ty(ty)? {
            TypeDef::Optional { value } => *value,
            _ => ty,
        };
        require(matches!(self.ty(ty)?, TypeDef::Vector { .. }), OperandType)?;
        Ok(ty)
    }

    pub(super) fn equality_key(&self, ty: TypeId) -> Check<bool> {
        Ok(kind::accepts(self.ty(ty)?, kind::ORDERED | kind::PRINCIPAL))
    }

    fn ordered(&self, ty: TypeId) -> Check<bool> {
        Ok(kind::accepts(self.ty(ty)?, kind::ORDERED))
    }

    /// Whether rows can be grouped by this type. A field that is absent is a
    /// key of its own. `null` and other unions are not keys.
    pub(super) fn groups(&self, ty: TypeId) -> Check<bool> {
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            self.charge(1)?;
            match self.ty(ty)? {
                TypeDef::Record { fields } => pending.extend(fields.values().map(|f| f.ty)),
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. },
                } => {}
                _ if self.ordered(ty)? => {}
                _ => return Ok(false),
            }
        }
        Ok(true)
    }
}

pub(super) struct QueryCheck<'s, 'p> {
    pub schema: &'s Schema<'p>,
    pub query: &'p QueryDef,
}

impl QueryCheck<'_, '_> {
    fn edge(&self, edge: &QueryEdge, before: usize) -> Check<TypeId> {
        let index = edge.node.0 as usize;
        require(index < before, QueryDependencyOrder)?;
        let node = self.query.nodes.get(index).ok_or(QueryDependencyOrder)?;
        self.schema.ty(edge.row_type)?;
        require(node.row_type == edge.row_type, QueryEdgeType)?;
        Ok(edge.row_type)
    }

    fn input(&self, required: ViewInput) -> Check {
        require(self.query.inputs.contains(&required), UndeclaredQueryInput)
    }

    // A guard list alone cannot account for refusal. The output, or a stage of a
    // list that the output reads, must actually pass the availability argument to
    // the named consumer.
    fn guarded_wish(&self, input: InputId) -> Check<bool> {
        let output = self.query.output.node.0 as usize;
        let mut read = vec![false; self.query.nodes.len()];
        for (index, node) in self.query.nodes.iter().enumerate().rev() {
            if index != output && !read[index] {
                continue;
            }
            if (index == output || matches!(node.operator, Operator::Project { .. }))
                && self.guards_wish(node, input)?
            {
                return Ok(true);
            }
            self.schema.charge_scan(node.operator.entries() + 1)?;
            node.operator.visit_inputs(|edge| {
                if let Some(read) = read.get_mut(edge.node.0 as usize) {
                    *read = true;
                }
            });
        }
        Ok(false)
    }

    fn guards_wish(&self, node: &QueryNode, input: InputId) -> Check<bool> {
        let (function, arguments) = match &node.operator {
            Operator::ApplyWithArguments {
                function,
                arguments,
                ..
            }
            | Operator::Project {
                function,
                arguments,
                ..
            } => (function, arguments),
            _ => return Ok(false),
        };
        let entries = self.query.guards.len() + self.query.parameters.len();
        self.schema
            .charge_scan(arguments.len().saturating_mul(entries))?;
        Ok(arguments.iter().any(|arg| {
            let QueryArgument::GuardedParameter {
                id,
                path,
                available: true,
            } = arg
            else {
                return false;
            };
            path.is_empty()
                && self
                    .query
                    .guards
                    .iter()
                    .any(|g| g.parameter == *id && g.path.is_empty() && g.consumer == *function)
                && self
                    .query
                    .parameters
                    .iter()
                    .any(|p| p.id == *id && p.source == ParameterSource::Input { input })
        }))
    }

    /// Checks that this query declares every input of a query that it reads.
    fn covers_inputs(&self, query: QueryId) -> Check {
        let inputs = &self.schema.query(query)?.inputs;
        self.schema.charge(inputs.len())?;
        require(inputs.is_subset(&self.query.inputs), UndeclaredQueryInput)
    }

    fn dependencies(&self) -> Check {
        let mut viewer = false;
        for parameter in &self.query.parameters {
            match parameter.source {
                ParameterSource::Input { input } => {
                    self.input(ViewInput::Binding { input })?;
                    let binding = self.schema.input(input)?;
                    if let Some(wish) = &binding.wish {
                        viewer |= wish.source == WishSource::Home;
                        if matches!(
                            self.schema.ty(binding.ty)?,
                            TypeDef::Array { .. }
                                | TypeDef::Reference {
                                    kind: RefKind::Collection { .. } | RefKind::Output { .. }
                                }
                        ) {
                            require(self.guarded_wish(input)?, InvalidInputKind)?;
                        }
                    }
                }
                ParameterSource::Viewer => {
                    viewer = true;
                    self.input(ViewInput::Viewer)?;
                }
                ParameterSource::CurrentDate => self.input(ViewInput::CurrentDate)?,
                ParameterSource::TimeBucket { seconds } => {
                    self.input(ViewInput::TimeBucket { seconds })?
                }
                _ => {}
            }
        }
        require(
            !(viewer || self.query.inputs.contains(&ViewInput::Viewer))
                || self.query.viewer_dependent,
            QueryViewerDependency,
        )?;
        for input in &self.query.inputs {
            self.schema.view_input(input)?;
            if self.query.row_set_mode == RowSetMode::Skip {
                match input {
                    ViewInput::Relation { relation }
                    | ViewInput::ThroughField {
                        target: relation, ..
                    }
                    | ViewInput::BindingRelation { relation, .. } => {
                        let allowed = self.schema.relation(*relation)?.allow_skip;
                        require(allowed || self.only_asks(*relation)?, QueryRowSetMode)?
                    }
                    ViewInput::Members { interface, .. } => require(
                        self.schema.interface(*interface)?.allow_skip,
                        QueryRowSetMode,
                    )?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Whether `relation` holds replies and no step of this query reads it as
    /// a source of its own. A reply that a listed row asked for has the label
    /// of that row, so the policy of the row's relation decides whether it can
    /// be left out. Only a scan leaves rows out. Every other read refuses the
    /// query.
    fn only_asks(&self, relation: RelationId) -> Check<bool> {
        if self
            .schema
            .plan
            .response_field(RuleId(relation.0))
            .is_none()
        {
            return Ok(false);
        }
        self.schema.charge_scan(self.query.nodes.len())?;
        Ok(!self.query.nodes.iter().any(|node| {
            matches!(
                node.operator,
                Operator::Scan { relation: read }
                    | Operator::PointRead { relation: read, .. }
                    | Operator::CollectionPointRead {
                        collection: CollectionSource::Relation { relation: read },
                        ..
                    } if read == relation
            )
        }))
    }

    fn function_dependencies(&self, id: FunctionId) -> Check {
        let (parameters, _) = self.schema.function_signature(id)?;
        if self.schema.member_reads[id.0 as usize] {
            self.input(ViewInput::Viewer)?;
        }
        if self.schema.role_reads[id.0 as usize] {
            self.input(ViewInput::Viewer)?;
            self.schema.role_query.set(true);
        }
        self.schema.charge(parameters.len())?;
        // Query operands carry no proof of the input that supplied a reference.
        for (index, &ty) in parameters.iter().enumerate() {
            require(
                self.schema
                    .required_binding(id, ParameterId(index as u32), ty)?
                    .is_none(),
                UndeclaredRead,
            )?;
        }
        let effects = &self.schema.function(id)?.effects;
        if effects.context.contains(&ContextValue::Time) {
            self.schema.charge_scan(self.query.inputs.len())?;
            require(
                self.query
                    .inputs
                    .iter()
                    .any(|input| matches!(input, ViewInput::TimeBucket { .. })),
                UndeclaredQueryInput,
            )?;
        }
        if effects.context.contains(&ContextValue::Principal) {
            self.input(ViewInput::Viewer)?;
        }
        let reads = &effects.reads;
        self.schema
            .charge(reads.relations.len() + reads.fields.len() + reads.inputs.len())?;
        for &relation in reads
            .relations
            .iter()
            .chain(reads.fields.iter().map(|field| &field.relation))
        {
            self.input(ViewInput::Relation { relation })?;
        }
        for &input in &reads.inputs {
            self.input(ViewInput::Binding { input })?;
        }
        for &query in &reads.queries {
            self.covers_inputs(query)?;
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn function(&self, id: FunctionId, parameters: &[TypeId]) -> Check<TypeId> {
        let (actual, result) = self.schema.pure(id)?;
        require(parameters == actual, FunctionSignature)?;
        self.function_dependencies(id)?;
        Ok(result)
    }

    fn predicate(&self, id: FunctionId, row: TypeId) -> Check {
        require(
            matches!(self.schema.ty(self.function(id, &[row])?)?, TypeDef::Bool),
            QueryOperatorType,
        )
    }

    fn array_sources(&self, index: usize, sources: &[QueryEdge], params: &[TypeId]) -> Check {
        for (source, &parameter) in sources.iter().zip(params) {
            require(
                matches!(self.schema.ty(parameter)?, TypeDef::Array { element } if *element == self.edge(source, index)?),
                QueryOperatorType,
            )?;
        }
        Ok(())
    }

    fn consumer_arguments(
        &self,
        function: FunctionId,
        parameters: &[TypeId],
        arguments: &[QueryArgument],
    ) -> Check {
        for (&parameter, argument) in parameters.iter().zip(arguments) {
            self.consumer_argument(function, parameter, argument)?;
        }
        Ok(())
    }

    /// One function supplies every shared value of a projection. It takes the
    /// arguments that stay the same for each row and returns one record.
    fn shared_arguments(
        &self,
        sources: usize,
        fixed: &[QueryArgument],
        shared: &[QueryArgument],
        inputs: &[TypeId],
        values: &[TypeId],
    ) -> Check {
        let Some(QueryArgument::Shared { function, .. }) = shared.first() else {
            return Ok(());
        };
        let record = self.function(*function, inputs)?;
        self.consumer_arguments(*function, &inputs[sources..], fixed)?;
        let TypeDef::Record { fields } = self.schema.ty(record)? else {
            return Err(FunctionSignature);
        };
        // The evaluator hands over the operands of the last instruction.
        let body = &self.schema.plan.functions[function.0 as usize].body;
        let results = body.instructions.iter().filter(|i| i.result.is_some());
        let slots = (inputs.len() + results.count()) as u32;
        require(
            matches!(
                body.instructions.last().map(|i| &i.operation),
                Some(Operation::RecordNew { fields })
                    if fields.iter().zip(0..).all(|(entry, field)| entry.field == field)
            ) && matches!(body.exit, Exit::Return { value: Some(id) } if id.0.checked_add(1) == Some(slots)),
            FunctionSignature,
        )?;
        for (argument, ty) in shared.iter().zip(values) {
            require(
                matches!(argument, QueryArgument::Shared { function: f, field }
                if f == function && fields.get(field).is_some_and(|f| {
                    f.ty == *ty && !f.optional && f.requires_integrity.is_none()
                })),
                FunctionSignature,
            )?;
        }
        Ok(())
    }

    fn consumer_argument(
        &self,
        function: FunctionId,
        parameter: TypeId,
        argument: &QueryArgument,
    ) -> Check {
        let ty = match argument {
            QueryArgument::GuardedParameter {
                id,
                path,
                available,
            } => {
                let guards = self.query.guards.len();
                self.schema
                    .charge_scan(guards.saturating_mul(1 + path.len()))?;
                require(
                    self.query.guards.iter().any(|guard| {
                        guard.consumer == function && guard.parameter == *id && guard.path == *path
                    }),
                    InvalidAvailability,
                )?;
                let ty = self.parameter_path(*id, path)?;
                if *available {
                    require(
                        matches!(self.schema.ty(parameter)?, TypeDef::Available { value } if *value == ty),
                        InvalidAvailability,
                    )?;
                    parameter
                } else {
                    ty
                }
            }
            _ => self.argument(argument, None)?,
        };
        require(parameter == ty, FunctionSignature)
    }

    pub fn argument(&self, argument: &QueryArgument, row: Option<TypeId>) -> Check<TypeId> {
        match argument {
            QueryArgument::Parameter { id } => self.parameter_path(*id, &[]),
            QueryArgument::GuardedParameter { .. } => Err(InvalidAvailability),
            // Only a projection has the rows that share one of these values.
            QueryArgument::Shared { .. } => Err(QueryOperatorType),
            QueryArgument::Constant { id } => self.schema.value_constant(*id),
            QueryArgument::Column { field } => {
                let ty = self
                    .schema
                    .row_field(row.ok_or(QueryOperatorType)?, *field)?;
                require(!ty.optional, QueryOperatorType)?;
                Ok(ty.ty)
            }
            QueryArgument::Compute { function } => self.function(*function, row.as_slice()),
            QueryArgument::ComputeWithParameter { id, function } => {
                self.function(*function, &[self.parameter_path(*id, &[])?])
            }
        }
    }

    fn parameter_path(&self, id: ParameterId, path: &[FieldId]) -> Check<TypeId> {
        self.schema.charge_scan(self.query.parameters.len())?;
        let mut ty = self
            .query
            .parameters
            .iter()
            .find(|p| p.id == id)
            .ok_or(UnknownParameter(id))?
            .ty;
        self.schema.charge(path.len())?;
        for &field in path {
            let field = match self.schema.ty(ty)? {
                TypeDef::Row { fields } => fields.get(&field),
                TypeDef::Record { fields } => fields.get(&field.0),
                _ => return Err(QueryOperatorType),
            }
            .ok_or(UnknownField(field))?;
            ty = field.ty;
        }
        Ok(ty)
    }

    fn arguments(
        &self,
        arguments: &PlanTable<ParameterId, QueryArgument>,
        params: &[Parameter],
    ) -> Check {
        let caller = params
            .iter()
            .filter(|param| param.source == ParameterSource::Caller);
        self.schema.charge_scan(params.len())?;
        let mut count = 0;
        for param in caller {
            let arg = arguments.get(&param.id).ok_or(UnknownParameter(param.id))?;
            require(self.argument(arg, None)? == param.ty, QueryOperatorType)?;
            count += 1;
        }
        require(arguments.len() == count, InvalidParameter)
    }

    pub fn window(&self, row: TypeId, spec: &Window) -> Check {
        self.schema.order(row, &spec.order)?;
        let slice = spec.anchor == WindowAnchor::Slice;
        require(!slice || spec.direction == Direction::Ascending, QueryOrder)?;
        for arg in spec.offset.iter().chain([&spec.count]) {
            let ty = self.schema.ty(self.argument(arg, None)?)?;
            let valid = match ty {
                TypeDef::Int | TypeDef::Number => true,
                TypeDef::Unit => slice,
                TypeDef::Optional { value } if slice => {
                    matches!(self.schema.ty(*value)?, TypeDef::Int | TypeDef::Number)
                }
                _ => false,
            };
            require(valid, QueryOperatorType)?;
        }
        if let WindowAnchor::Cursor { value } = &spec.anchor {
            require(
                matches!(
                    self.schema.ty(self.argument(value, None)?)?,
                    TypeDef::Opaque
                ),
                QueryOperatorType,
            )?;
        }
        Ok(())
    }

    pub fn identity(&self, identity: &ElementIdentity) -> Check {
        let node = |id: NodeId| require((id.0 as usize) < self.query.nodes.len(), QueryIdentity);
        match *identity {
            ElementIdentity::Untraced => {}
            ElementIdentity::Input { from } => node(from)?,
            ElementIdentity::Join { left, right, site } => {
                node(left)?;
                node(right)?;
                require(matches!(self.query.nodes[self.query.output.node.0 as usize].operator,
                    Operator::Join { left: ref l, right: ref r, site: s, .. } if l.node == left && r.node == right && site == s)
                    || self.query.nodes.iter().any(|n| matches!(n.operator, Operator::Join { left: ref l, right: ref r, site: s, .. } if l.node == left && r.node == right && site == s)), QueryIdentity)?;
            }
            ElementIdentity::Group { key, site } => {
                self.schema.pure(key)?;
                require(self.query.nodes.iter().any(|node| matches!(node.operator, Operator::Group { key: k, site: s, .. } if k == key && s == site)), QueryIdentity)?;
            }
            ElementIdentity::Distinct { key, site } => {
                self.schema.pure(key)?;
                require(self.query.nodes.iter().any(|node| matches!(node.operator, Operator::Distinct { key: k, site: s, .. } | Operator::FirstRows { key:k,site:s,.. } if k == key && s == site)), QueryIdentity)?;
            }
            ElementIdentity::SubKey { from, key, site } => {
                node(from)?;
                self.schema.pure(key)?;
                require(self.query.nodes.iter().any(|node| matches!(&node.operator, Operator::Map { from: edge, sub_key: Some(sub), .. } if edge.node == from && sub.key == key && sub.site == site)), QueryIdentity)?;
            }
        }
        Ok(())
    }

    fn trace_identity(
        &self,
        node: NodeId,
        operator: &Operator,
        prior: &[ElementIdentity],
    ) -> Check<ElementIdentity> {
        let trace = |edge: &QueryEdge| prior[edge.node.0 as usize].clone();
        let traced = |edge: &QueryEdge| trace(edge) != ElementIdentity::Untraced;
        Ok(match operator {
            op if self.schema.plan.member_scan(op).is_some() => {
                ElementIdentity::Input { from: node }
            }
            Operator::Scan { .. }
            | Operator::PointRead { .. }
            | Operator::CollectionPointRead { .. } => ElementIdentity::Input { from: node },
            Operator::Input { input, .. }
                if matches!(
                    self.schema.ty(self.schema.input(*input)?.ty)?,
                    TypeDef::Reference {
                        kind: RefKind::Collection { .. }
                    }
                ) =>
            {
                ElementIdentity::Input { from: node }
            }
            Operator::Sort { from, .. }
            | Operator::Project { from, .. }
            | Operator::Filter { from, .. }
            | Operator::Lookup { from, .. }
            | Operator::Members { from, .. }
            | Operator::Window { from, .. }
            | Operator::Map {
                from,
                sub_key: None,
                ..
            }
            | Operator::TextSearch { from, .. }
            | Operator::Nearest { from, .. }
            | Operator::RecomputedSearch { from, .. } => trace(from),
            Operator::Map {
                from,
                sub_key: Some(sub),
                ..
            } if traced(from) => ElementIdentity::SubKey {
                from: from.node,
                key: sub.key,
                site: sub.site,
            },
            Operator::Join {
                left, right, site, ..
            } if traced(left) && traced(right) => ElementIdentity::Join {
                left: left.node,
                right: right.node,
                site: *site,
            },
            Operator::Union { sources } if sources.iter().all(traced) => {
                ElementIdentity::Input { from: node }
            }
            Operator::IndexedSearch { sources, .. } if sources.len() == 1 => {
                trace(&sources[0].from)
            }
            Operator::Group {
                from, key, site, ..
            } if traced(from) => ElementIdentity::Group {
                key: *key,
                site: *site,
            },
            Operator::FirstRows {
                from, key, site, ..
            }
            | Operator::Distinct { from, key, site }
                if traced(from) =>
            {
                ElementIdentity::Distinct {
                    key: *key,
                    site: *site,
                }
            }
            _ => ElementIdentity::Untraced,
        })
    }

    pub(super) fn per_row_identity(
        &self,
        edge: &QueryEdge,
        source: &QueryDef,
        identity: &ElementIdentity,
        trace: &mut Correspondence,
    ) -> Check {
        require(
            *identity != ElementIdentity::Untraced
                && source.output.row_type == edge.row_type
                && source.row_set_mode == self.query.row_set_mode,
            QueryIdentity,
        )?;
        self.schema.charge(
            source.parameters.len()
                + source
                    .guards
                    .iter()
                    .map(|guard| 1 + guard.path.len())
                    .sum::<usize>(),
        )?;
        require(
            source.parameters == self.query.parameters && source.guards == self.query.guards,
            QueryIdentity,
        )?;

        let mut pending = vec![(edge.node, source.output.node)];
        trace.generation += 1;
        let generation = trace.generation;
        if trace.mapping.len() < self.query.nodes.len() {
            trace.mapping.resize(self.query.nodes.len(), (0, NodeId(0)));
        }
        if trace.used.len() < source.nodes.len() {
            trace.used.resize(source.nodes.len(), 0);
        }
        while let Some((consumer, producer)) = pending.pop() {
            self.schema.charge(1)?;
            let entry = trace
                .mapping
                .get_mut(consumer.0 as usize)
                .ok_or(QueryIdentity)?;
            if entry.0 == generation {
                require(entry.1 == producer, QueryIdentity)?;
                continue;
            }
            *entry = (generation, producer);
            let seen = trace
                .used
                .get_mut(producer.0 as usize)
                .ok_or(QueryIdentity)?;
            require(*seen != generation, QueryIdentity)?;
            *seen = generation;
            let consumer = self
                .query
                .nodes
                .get(consumer.0 as usize)
                .ok_or(QueryIdentity)?;
            let producer = source.nodes.get(producer.0 as usize).ok_or(QueryIdentity)?;
            require(consumer.row_type == producer.row_type, QueryIdentity)?;
            self.schema
                .charge(consumer.operator.entries() + producer.operator.entries())?;
            require(
                corresponding(&consumer.operator, &producer.operator, &mut pending),
                QueryIdentity,
            )?;
        }

        let mapped = |id: NodeId| {
            trace
                .mapping
                .get(id.0 as usize)
                .filter(|(seen, _)| *seen == generation)
                .map(|(_, node)| *node)
                .ok_or(QueryIdentity)
        };
        let normalized = match *identity {
            ElementIdentity::Input { from } => ElementIdentity::Input {
                from: mapped(from)?,
            },
            ElementIdentity::Join { left, right, site } => ElementIdentity::Join {
                left: mapped(left)?,
                right: mapped(right)?,
                site,
            },
            ElementIdentity::SubKey { from, key, site } => ElementIdentity::SubKey {
                from: mapped(from)?,
                key,
                site,
            },
            _ => identity.clone(),
        };
        require(normalized == source.identity, QueryIdentity)
    }

    /// Resolves the index of a scan after checking the source edge.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn scan_index(&self, from: &QueryEdge, index: SearchIndexId) -> Check<&IndexDef> {
        let Operator::Scan { relation } = self.query.nodes[from.node.0 as usize].operator else {
            return Err(QueryOperatorType);
        };
        self.schema
            .relation(relation)?
            .indexes
            .get(&index)
            .ok_or(UnknownIndex(index))
    }

    pub(super) fn operator(
        &self,
        index: usize,
        node: &QueryNode,
        identities: &[ElementIdentity],
        trace: &mut Correspondence,
    ) -> Check {
        let edge = |edge| self.edge(edge, index);
        let s = self.schema;
        let out = node.row_type;
        let equal = |actual| require(actual == out, QueryOperatorType);
        match &node.operator {
            Operator::Present { field } => {
                let def = s
                    .relation(field.relation)?
                    .fields
                    .get(&field.field)
                    .ok_or(QueryOperatorType)?;
                let TypeDef::Record { fields } = s.ty(out)? else {
                    return Err(QueryOperatorType);
                };
                require(
                    def.storage == StorageClass::Presence
                        && (fields.len() == 3
                            || (fields.len() == 4
                                && fields
                                    .get(&3)
                                    .is_some_and(|t| matches!(s.ty(t.ty), Ok(TypeDef::Number)))))
                        && fields
                            .get(&0)
                            .is_some_and(|t| matches!(s.ty(t.ty), Ok(TypeDef::Bool)))
                        && fields
                            .get(&1)
                            .is_some_and(|t| matches!(s.ty(t.ty), Ok(TypeDef::Principal)))
                        && fields.get(&2).is_some_and(|t| t.ty == def.ty.ty)
                        && fields
                            .values()
                            .all(|t| !t.optional && t.requires_integrity.is_none()),
                    QueryOperatorType,
                )?;
                self.input(ViewInput::Relation {
                    relation: field.relation,
                })?;
            }
            Operator::Scan { relation } | Operator::PointRead { relation, .. } => {
                let rel = s.relation(*relation)?;
                if !matches!((&node.operator,s.ty(out)?, &rel.source),(Operator::Scan{..},TypeDef::Reference{kind:RefKind::RowRef{row_type}},RelationSource::Stored) if *row_type==rel.row_type)
                {
                    equal(rel.row_type)?;
                }
                self.input(ViewInput::Relation {
                    relation: *relation,
                })?;
                if let Operator::PointRead { reference, .. } = &node.operator {
                    self.point_reference(reference, out)?;
                }
            }
            Operator::Input { input, arguments } => {
                let binding = s.input(*input)?;
                if binding.wish.is_some() {
                    require(self.guarded_wish(*input)?, InvalidInputKind)?;
                }
                self.input(ViewInput::Binding { input: *input })?;
                match s.ty(binding.ty)? {
                    TypeDef::Reference {
                        kind: RefKind::Query { signature },
                    } => {
                        equal(s.signature(*signature)?.1)?;
                        let InputKind::Query { parameters } = &binding.kind else {
                            return Err(InvalidInputKind);
                        };
                        self.arguments(arguments, parameters)?;
                    }
                    TypeDef::Reference {
                        kind: RefKind::Collection { row_type } | RefKind::Output { row_type },
                    }
                    | TypeDef::Array { element: row_type } => {
                        equal(*row_type)?;
                        require(arguments.is_empty(), InvalidParameter)?;
                    }
                    TypeDef::Optional { value } if matches!(binding.kind, InputKind::Value) => {
                        let TypeDef::Array { element } = s.ty(*value)? else {
                            return Err(QueryOperatorType);
                        };
                        equal(*element)?;
                        require(arguments.is_empty(), InvalidParameter)?;
                    }
                    TypeDef::Reference {
                        kind: kind @ RefKind::Members { .. },
                    } => {
                        equal(s.member_row(kind)?)?;
                        require(arguments.is_empty(), InvalidParameter)?;
                    }
                    _ => return Err(QueryOperatorType),
                }
            }
            Operator::Lookup { from, field } => {
                let source = edge(from)?;
                let RefKind::RowRef { row_type } = s.reference(s.row_field(source, *field)?.ty)?
                else {
                    return Err(InvalidReferenceKind);
                };
                equal(*row_type)?;
                for &relation in s.relations_for(source)? {
                    for &target in s.relations_for(*row_type)? {
                        self.input(ViewInput::ThroughField {
                            field: FieldUse {
                                relation,
                                field: *field,
                            },
                            target,
                        })?;
                    }
                }
                for &target in s.relations_for(*row_type)? {
                    s.charge_scan(self.query.inputs.len())?;
                    require(self.query.inputs.iter().any(|input| matches!(input, ViewInput::ThroughField { field: use_, target: r } if *r == target && use_.field == *field)
                        || matches!(input, ViewInput::Relation { relation } | ViewInput::BindingRelation { relation, .. } if *relation == target)), UndeclaredQueryInput)?;
                }
            }
            Operator::FirstRows {
                from, key, compare, ..
            } => {
                let input = edge(from)?;
                let group = self.function(*key, &[input])?;
                require(s.equality_key(group)?, QueryOperatorType)?;
                if let Some(compare) = compare {
                    let result = self.function(*compare, &[input, input])?;
                    require(matches!(s.ty(result)?, TypeDef::Number), QueryOperatorType)?;
                    equal(input)?;
                } else {
                    equal(group)?;
                }
            }
            Operator::Filter {
                from,
                predicate: function,
            }
            | Operator::Sort {
                from,
                compare: function,
            }
            | Operator::Distinct {
                from,
                key: function,
                ..
            } => {
                equal(edge(from)?)?;
                let (arity, mask) = match node.operator {
                    Operator::Filter { .. } => (1, kind::BOOL),
                    Operator::Sort { .. } => (2, kind::NUMBER),
                    _ => (1, kind::ORDERED),
                };
                let result = self.function(*function, &[out, out][..arity])?;
                require(kind::accepts(s.ty(result)?, mask), QueryOperatorType)?;
                if matches!(node.operator, Operator::Distinct { .. }) {
                    require(
                        matches!(s.ty(out)?, TypeDef::Row { .. }) || result == out,
                        QueryOperatorType,
                    )?;
                }
            }
            Operator::Map {
                from,
                function,
                sub_key,
            } => {
                let result = self.function(*function, &[edge(from)?])?;
                if let Some(sub_key) = sub_key {
                    require(
                        matches!(s.ty(result)?, TypeDef::Array { element } if *element == out),
                        QueryOperatorType,
                    )?;
                    let key = self.function(sub_key.key, &[out])?;
                    require(s.ordered(key)?, QueryIdentity)?;
                } else {
                    equal(result)?;
                }
            }
            Operator::Join {
                left,
                right,
                on,
                kind,
                ..
            } => {
                let left = s.row(edge(left)?)?;
                let right = s.row(edge(right)?)?;
                require(!on.is_empty(), QueryOperatorType)?;
                for key in on {
                    let l = left.get(&key.left).ok_or(UnknownField(key.left))?;
                    let r = right.get(&key.right).ok_or(UnknownField(key.right))?;
                    require(
                        l.ty == r.ty
                            && (s.equality_key(l.ty)?
                                || matches!(
                                    s.ty(l.ty)?,
                                    TypeDef::Reference {
                                        kind: RefKind::RowRef { .. }
                                    }
                                )),
                        QueryOperatorType,
                    )?;
                }
                self.join_fields(s.row(out)?, left, right, kind)?;
            }
            Operator::Group {
                from,
                key,
                aggregates,
                ..
            } => {
                let row = edge(from)?;
                let key = self.function(*key, &[row])?;
                require(s.groups(key)?, QueryOperatorType)?;
                let columns = s.row(out)?;
                require(columns.len() == aggregates.len() + 1, QueryOperatorType)?;
                for (&field, ty) in columns {
                    if let Some(aggregate) = aggregates.get(&field) {
                        self.aggregate(row, ty, aggregate)?;
                    } else {
                        require(ty.ty == key && !ty.optional, QueryOperatorType)?;
                    }
                }
                for &field in aggregates.keys() {
                    s.row_field(out, field)?;
                }
            }
            Operator::Window { from, spec } => {
                equal(edge(from)?)?;
                self.window(out, spec)?;
            }
            Operator::Union { sources } => {
                require(!sources.is_empty(), QueryOperatorType)?;
                for source in sources {
                    equal(edge(source)?)?;
                }
            }
            Operator::PerRow { from, sub_plan } | Operator::PerRowRef { from, sub_plan, .. } => {
                let owner = edge(from)?;
                let sub = s.sub_plan(*sub_plan)?;
                let SubPlanMode::PerRow { query } = sub.mode else {
                    return Err(QueryIdentity);
                };
                self.per_row_identity(
                    from,
                    s.query(query)?,
                    &identities[from.node.0 as usize],
                    trace,
                )?;
                if let Operator::PerRowRef { pattern, .. } = node.operator {
                    let mut edge = from;
                    loop {
                        match &self.query.nodes[edge.node.0 as usize].operator {
                            Operator::Scan { .. }
                            | Operator::Input { .. }
                            | Operator::PointRead { .. } => break,
                            Operator::Filter { from, .. }
                            | Operator::Window { from, .. }
                            | Operator::Sort { from, .. } => edge = from,
                            _ => return Err(InvalidReferenceOrigin),
                        }
                    }
                    let pattern = s.row_field(owner, pattern)?;
                    require(
                        matches!((s.reference(pattern.ty)?, &sub.target),
                        (RefKind::PatternRef { interface: i }, SubPlanTarget::Reference { interface }) if i == interface),
                        InvalidReferenceKind,
                    )?;
                } else {
                    require(
                        matches!(sub.target, SubPlanTarget::Plan { .. }),
                        InvalidReferenceKind,
                    )?;
                }
                self.instance_type(out, owner, &sub.target)?;
            }
            Operator::Members { from, interface } => {
                let row = edge(from)?;
                let contract = s.interface(*interface)?;
                require(
                    matches!(s.reference(row)?, RefKind::Instance { interface: id } if id == interface),
                    InvalidReferenceKind,
                )?;
                let columns = s.row(out)?;
                require(contract.outputs.len() == columns.len(), QueryOperatorType)?;
                s.charge(columns.len())?;
                for (id, field) in &contract.outputs {
                    require(
                        s.row_field(out, FieldId(id.0))? == &field.ty,
                        QueryOperatorType,
                    )?;
                }
                let source = &self.query.nodes[from.node.0 as usize].operator;
                let collection = match source {
                    Operator::Scan { relation } => CollectionSource::Relation {
                        relation: *relation,
                    },
                    Operator::Input { input, .. } => CollectionSource::Binding { input: *input },
                    _ => return Err(QueryOperatorType),
                };
                self.input(ViewInput::Members {
                    collection,
                    interface: *interface,
                })?;
            }
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter,
                first,
            } => {
                require(!first || *filter, QueryOperatorType)?;
                let (actual, result) = s.pure(*function)?;
                require(
                    actual.len() == sources.len() + arguments.len() + 1,
                    FunctionSignature,
                )?;
                self.array_sources(index, sources, actual)?;
                let (fixed, shared) = QueryArgument::split_shared(arguments);
                self.consumer_arguments(*function, &actual[sources.len()..], fixed)?;
                let (inputs, values) = actual.split_at(sources.len() + fixed.len());
                self.shared_arguments(sources.len(), fixed, shared, inputs, values)?;
                let source = edge(from)?;
                require(actual.last() == Some(&source), FunctionSignature)?;
                self.function_dependencies(*function)?;
                if *filter {
                    equal(source)?;
                    require(kind::accepts(s.ty(result)?, kind::BOOL), QueryOperatorType)?;
                } else {
                    equal(result)?;
                }
            }
            Operator::Apply { sources, function }
            | Operator::ApplyWithArguments {
                sources, function, ..
            } => {
                let arguments = match &node.operator {
                    Operator::ApplyWithArguments { arguments, .. } => arguments.as_slice(),
                    _ => &[],
                };
                let (params, result) = s.pure(*function)?;
                require(
                    params.len() == sources.len() + arguments.len(),
                    FunctionSignature,
                )?;
                self.consumer_arguments(*function, &params[sources.len()..], arguments)?;
                self.array_sources(index, sources, params)?;
                require(
                    matches!(s.ty(result)?, TypeDef::Array { element } if *element == out),
                    QueryOperatorType,
                )?;
                self.function_dependencies(*function)?;
            }
            Operator::IndexedSearch {
                sources,
                target,
                rows,
                function,
                ..
            } => {
                require(!sources.is_empty(), QueryOperatorType)?;
                let target = self.argument(target, None)?;
                let (params, result) = s.pure(*function)?;
                require(params.len() == 3 && params[2] == target, FunctionSignature)?;
                let TypeDef::Array { element: keys } = s.ty(params[1])? else {
                    return Err(QueryOperatorType);
                };
                for source in sources {
                    let row = edge(&source.from)?;
                    let index = self.scan_index(&source.from, source.index)?;
                    let IndexDef::Search {
                        key,
                        filter,
                        parts,
                        spec,
                        ..
                    } = index
                    else {
                        return Err(QueryOperatorType);
                    };
                    require(self.function(*key, &[row])? == *keys, QueryOperatorType)?;
                    match spec {
                        SearchSpec::Text { .. } => {
                            require(matches!(s.ty(target)?, TypeDef::String), QueryOperatorType)?
                        }
                        SearchSpec::Vector { .. } => require(
                            s.search_vector_type(*keys)? == s.search_vector_type(target)?,
                            QueryOperatorType,
                        )?,
                    }
                    if let Some(filter) = filter {
                        self.predicate(*filter, row)?;
                    }
                    require(parts.len() == source.parts.len(), QueryOperatorType)?;
                    for (&key, value) in parts.iter().zip(&source.parts) {
                        require(
                            self.function(key, &[row])? == self.argument(value, None)?,
                            QueryOperatorType,
                        )?;
                    }
                    require(
                        source
                            .project
                            .map(|id| self.function(id, &[row]))
                            .transpose()?
                            .unwrap_or(row)
                            == *rows,
                        QueryOperatorType,
                    )?;
                }
                require(
                    matches!(s.ty(params[0])?, TypeDef::Array { element } if element == rows),
                    QueryOperatorType,
                )?;
                self.search_hits(result, out)?;
                self.function_dependencies(*function)?;
            }
            Operator::RecomputedSearch {
                from,
                target,
                function,
                ..
            } => {
                let row = edge(from)?;
                let target = self.argument(target, None)?;
                let (params, result) = s.pure(*function)?;
                require(
                    params.len() == 2
                        && params[1] == target
                        && matches!(s.ty(params[0])?, TypeDef::Array { element } if *element == row),
                    FunctionSignature,
                )?;
                require(
                    matches!(s.ty(target)?, TypeDef::String)
                        || s.search_vector_type(target).is_ok(),
                    QueryOperatorType,
                )?;
                self.search_hits(result, out)?;
                self.function_dependencies(*function)?;
            }
            Operator::TextSearch {
                from, index, text, ..
            }
            | Operator::Nearest {
                from,
                index,
                target: text,
            } => {
                equal(edge(from)?)?;
                let def = self.scan_index(from, *index)?;
                let arg = s.ty(self.argument(text, None)?)?;
                let filter = match (&node.operator, def, arg) {
                    (
                        Operator::TextSearch { .. },
                        IndexDef::Text { filter, .. },
                        TypeDef::String,
                    ) => filter,
                    (
                        Operator::Nearest { .. },
                        IndexDef::Vector { filter, .. },
                        TypeDef::Vector { .. },
                    ) => filter,
                    _ => return Err(QueryOperatorType),
                };
                if let Some(filter) = filter {
                    self.function_dependencies(*filter)?;
                }
            }
            Operator::CollectionPointRead {
                collection,
                reference,
            } => {
                equal(s.collection_type(collection)?)?;
                self.point_reference(reference, out)?;
                match collection {
                    CollectionSource::Relation { relation } => self.input(ViewInput::Relation {
                        relation: *relation,
                    })?,
                    CollectionSource::Binding { input } => {
                        self.input(ViewInput::Binding { input: *input })?
                    }
                    CollectionSource::Query { query } => self.covers_inputs(*query)?,
                    CollectionSource::Field { field } => {
                        self.collection_field_inputs(field, out)?
                    }
                }
            }
        }
        Ok(())
    }

    fn collection_field_inputs(&self, field: &FieldUse, row: TypeId) -> Check {
        self.input(ViewInput::Relation {
            relation: field.relation,
        })?;
        let targets = self.schema.relations_for(row)?;
        require(!targets.is_empty(), UndeclaredQueryInput)?;
        for &target in targets {
            self.input(ViewInput::ThroughField {
                field: field.clone(),
                target,
            })?;
        }
        Ok(())
    }

    /// Checks the executor's (source position, authored hit, score or distance) tuple.
    fn search_hits(&self, result: TypeId, out: TypeId) -> Check {
        let s = self.schema;
        let TypeDef::Array { element } = s.ty(result)? else {
            return Err(QueryOperatorType);
        };
        use SearchField::*;
        const HIT: &[SearchField] = &[Scalar(kind::INT), Hit, Scalar(kind::NUMBER)];
        s.search_record(*element, HIT, Some(out))
    }

    fn incremental(
        &self,
        query: QueryId,
        sources: &[Option<RelationId>],
        operator: &Operator,
    ) -> Check {
        let s = self.schema;
        // Each index of the source can compare its keys with that many columns.
        let source = |edge: &QueryEdge, columns: usize| -> Check<_> {
            let source = s.relation(sources[edge.node.0 as usize].ok_or(QueryIncremental)?)?;
            s.charge_scan(source.indexes.len().saturating_mul(columns))?;
            Ok(source)
        };
        match operator {
            Operator::FirstRows { .. }
            | Operator::Sort { .. }
            | Operator::Project { .. }
            | Operator::Apply { .. }
            | Operator::ApplyWithArguments { .. }
            | Operator::IndexedSearch { .. }
            | Operator::RecomputedSearch { .. } => Err(QueryIncremental),
            Operator::Lookup { from, field } => {
                let source = source(from, 1)?;
                require(source.indexes.values().any(|index| matches!(index, IndexDef::Inverse { reference } if reference == field)), QueryIncremental)
            }
            Operator::Join {
                left, right, on, ..
            } => {
                for (side, is_left) in [(left, true), (right, false)] {
                    let source = source(side, on.len())?;
                    require(
                        source.indexes.values().any(|index| {
                            let IndexDef::Ordered { keys } = index else {
                                return false;
                            };
                            keys.len() > on.len()
                                && keys.iter().zip(on).all(|(key, join)| {
                                    key.column
                                        == (OrderColumn::Field {
                                            field: if is_left { join.left } else { join.right },
                                        })
                                })
                        }),
                        QueryIncremental,
                    )?;
                }
                Ok(())
            }
            Operator::Window { from, spec } => {
                let source = source(from, spec.order.len())?;
                let implicit = spec.order.len() == 1
                    || (spec.order.len() == 2
                        && spec.order[0].column == OrderColumn::InputOrder
                        && matches!(source.source, RelationSource::Occurrences { .. }));
                require(implicit || source.indexes.values().any(|index| matches!(index, IndexDef::Ordered { keys } if *keys == spec.order)), QueryIncremental)
            }
            Operator::Group { .. } | Operator::Distinct { .. } => {
                require(s.has_grouped_relation(query), QueryIncremental)
            }
            _ => Ok(()),
        }
    }

    fn instance_type(&self, ty: TypeId, owner: TypeId, target: &SubPlanTarget) -> Check {
        let interface = match self.schema.reference(ty)? {
            RefKind::Instance { interface } => *interface,
            RefKind::PerRowRef {
                interface,
                owner: reference,
            } => {
                require(
                    matches!(self.schema.reference(*reference)?, RefKind::RowRef { row_type } if *row_type == owner),
                    InvalidReferenceKind,
                )?;
                *interface
            }
            _ => return Err(InvalidReferenceKind),
        };
        self.schema.instance_interface(target, interface)
    }

    fn point_reference(&self, argument: &QueryArgument, row: TypeId) -> Check {
        require(
            matches!(self.schema.reference(self.argument(argument, None)?)?, RefKind::RowRef { row_type } if *row_type == row),
            InvalidReferenceKind,
        )
    }

    fn join_fields(
        &self,
        output: &Fields,
        left: &Fields,
        right: &Fields,
        kind: &JoinKind,
    ) -> Check {
        let matched = match *kind {
            JoinKind::Inner => None,
            JoinKind::Left { matched } => {
                let ty = output.get(&matched).ok_or(UnknownField(matched))?;
                require(
                    !ty.optional && matches!(self.schema.ty(ty.ty)?, TypeDef::Bool),
                    QueryOperatorType,
                )?;
                Some(matched)
            }
        };
        require(
            output.len() == left.len() + right.len() + usize::from(matched.is_some()),
            QueryOperatorType,
        )?;
        self.schema.charge(output.len())?;
        for (fields, optional) in [(left, false), (right, matched.is_some())] {
            for (&id, field) in fields {
                let mut field = field.clone();
                field.optional |= optional;
                require(output.get(&id) == Some(&field), QueryOperatorType)?;
            }
        }
        Ok(())
    }

    fn aggregate(&self, row: TypeId, out: &FieldType, aggregate: &Aggregate) -> Check {
        let s = self.schema;
        if let Some(predicate) = aggregate.predicate {
            self.predicate(predicate, row)?;
        }
        if let Some(empty) = aggregate.empty {
            require(s.value_constant(empty)? == out.ty, QueryOperatorType)?;
        }
        let value = aggregate
            .value
            .map(|id| self.function(id, &[row]))
            .transpose()?;
        let valid = match aggregate.kind {
            AggregateKind::Count | AggregateKind::Exists => {
                let mask = if aggregate.kind == AggregateKind::Count {
                    kind::INDEX
                } else {
                    kind::BOOL
                };
                kind::accepts(s.ty(out.ty)?, mask) && !out.optional
            }
            AggregateKind::Collect => {
                value.is_none()
                    && aggregate.empty.is_none()
                    && !out.optional
                    && matches!(s.ty(out.ty)?, TypeDef::Array { element } if *element == row)
            }
            AggregateKind::Sum
            | AggregateKind::Average
            | AggregateKind::Min
            | AggregateKind::Max => {
                let mask = match aggregate.kind {
                    AggregateKind::Min | AggregateKind::Max => kind::ORDERED,
                    _ => kind::NUMERIC,
                };
                value == Some(out.ty) && kind::accepts(s.ty(out.ty)?, mask)
            }
        };
        require(valid, QueryOperatorType)
    }
}

/// Recognizes a verified sort by subtraction of the same numeric record
/// field, consumed in input order. Arbitrary comparators may fault or read
/// other data and must run through the full comparison schedule.
pub fn numeric_window_sort(
    plan: &ExecutablePlan,
    compare: FunctionId,
    spec: &Window,
) -> Option<(FieldId, Direction)> {
    if !matches!(spec.anchor, WindowAnchor::Start | WindowAnchor::Slice)
        || spec.direction != Direction::Ascending
        || !matches!(
            spec.order.as_slice(),
            [
                OrderKey {
                    column: OrderColumn::InputOrder,
                    direction: Direction::Ascending
                },
                OrderKey {
                    column: OrderColumn::RowIdentity,
                    ..
                }
            ]
        )
    {
        return None;
    }
    let body = &plan.functions.get(compare.0 as usize)?.body;
    let [a, b, diff] = body.instructions.as_slice() else {
        return None;
    };
    let (
        Operation::RecordGet {
            record: first,
            field,
        },
        Operation::RecordGet {
            record: second,
            field: other,
        },
    ) = (&a.operation, &b.operation)
    else {
        return None;
    };
    if field != other
        || !matches!(
            diff.operation,
            Operation::NumberArithmetic {
                op: Arithmetic::Subtract,
                left: ValueId(2),
                right: ValueId(3)
            }
        )
        || !matches!(
            body.exit,
            Exit::Return {
                value: Some(ValueId(4))
            }
        )
    {
        return None;
    }
    let direction = match (first.0, second.0) {
        (0, 1) => Direction::Ascending,
        (1, 0) => Direction::Descending,
        _ => return None,
    };
    Some((FieldId(*field), direction))
}

/// Whether a function reads only the length of its one source. No later
/// instruction can read the array, an element, or the source relation.
pub fn reads_only_length(
    plan: &ExecutablePlan,
    function: FunctionId,
    sources: &[QueryEdge],
) -> bool {
    let Some(function) = plan.functions.get(function.0 as usize) else {
        return false;
    };
    let body = &function.body;
    let Some((first, rest)) = body.instructions.split_first() else {
        return false;
    };
    sources.len() == 1
        && matches!(first.operation, Operation::ArrayLen { array: ValueId(0) })
        && rest.iter().all(|step| match &step.operation {
            Operation::Constant { .. } | Operation::NumberCompare { .. } => true,
            Operation::Convert { value, .. } => value.0 != 0,
            Operation::RecordNew { fields } => fields.iter().all(|f| f.value.0 != 0),
            Operation::ArrayNew { elements } => elements.iter().all(|v| v.0 != 0),
            _ => false,
        })
        && matches!(body.exit, Exit::Return { value: Some(id) } if id.0 != 0)
}

/// The index key of a window over a sort of a stored relation's rows by one
/// of their number fields: the field in the sort's direction, then the
/// collection's order, then the row's identity, which is the order a stable
/// sort leaves equal fields in (PLAN-101).
pub fn sorted_window_key(field: FieldId, direction: Direction) -> Vec<OrderKey> {
    let key = |column, direction| OrderKey { column, direction };
    vec![
        key(OrderColumn::Field { field }, direction),
        key(OrderColumn::InputOrder, Direction::Ascending),
        key(OrderColumn::RowIdentity, Direction::Ascending),
    ]
}

/// Recognizes a sort of a relation's rows by the difference of one number
/// field, as `(a, b) => a.field - b.field` or its reverse compiles for a
/// collection of stored rows. The field is a required number of the
/// relation's own row, so no row is without the key. A row whose field is
/// NaN, which the comparison finds equal to every number, makes the
/// comparison differ from the order of an index, and the reader of an index
/// checks for one. The index ties the two zeros, as the comparison does.
pub fn row_field_sort(
    plan: &ExecutablePlan,
    compare: FunctionId,
) -> Option<(RelationId, FieldId, Direction)> {
    let body = &plan.functions.get(compare.0 as usize)?.body;
    let [first, a, second, b, diff] = body.instructions.as_slice() else {
        return None;
    };
    let (
        Operation::RowResolve {
            relation,
            row: first_row,
        },
        Operation::RowGet {
            row: ValueId(2),
            field,
        },
        Operation::RowResolve {
            relation: other_relation,
            row: second_row,
        },
        Operation::RowGet {
            row: ValueId(4),
            field: other,
        },
        Operation::NumberArithmetic {
            op: Arithmetic::Subtract,
            left: ValueId(3),
            right: ValueId(5),
        },
        Exit::Return {
            value: Some(ValueId(6)),
        },
    ) = (
        &first.operation,
        &a.operation,
        &second.operation,
        &b.operation,
        &diff.operation,
        &body.exit,
    )
    else {
        return None;
    };
    let definition = plan.relations.get(relation)?;
    let column = definition.fields.get(field)?;
    if body.parameters.len() != 2
        || relation != other_relation
        || field != other
        || column.ty.optional
        || column.ty.requires_integrity.is_some()
        || column.nested_path.is_some()
        || !matches!(plan.types.get(column.ty.ty.0 as usize)?, TypeDef::Number)
    {
        return None;
    }
    // The comparison is positive where its first row sorts after its second.
    let direction = match (first_row.0, second_row.0) {
        (0, 1) => Direction::Ascending,
        (1, 0) => Direction::Descending,
        _ => return None,
    };
    Some((*relation, *field, direction))
}

impl VerifiedPlan<'_> {
    /// Checks a view at installation, once the host has resolved bindings,
    /// expiring relations and remote mirrors. The portable check proves the
    /// operator and transitive function reads independently of this metadata.
    pub fn verify_view_inputs(
        &self,
        id: ViewId,
        expiring: &std::collections::BTreeSet<RelationId>,
        mirrors: &std::collections::BTreeSet<InputId>,
        bindings: &std::collections::BTreeMap<InputId, RelationId>,
    ) -> Result<(), PlanRejection> {
        use super::diagnostics::{UndeclaredQueryInput, UnknownView};

        let view = self.plan.views.get(&id).ok_or(UnknownView(id))?;
        let check = |input| require(view.inputs.contains(&input), UndeclaredQueryInput);
        let mut relations = PlanSet::new();
        let mut expressions = vec![&view.label];
        while let Some(expr) = expressions.pop() {
            match expr {
                LabelExpr::Join { terms } => expressions.extend(terms),
                LabelExpr::Field { field } => check(ViewInput::Relation {
                    relation: field.relation,
                })?,
                LabelExpr::Existence { relation } => check(ViewInput::Relation {
                    relation: *relation,
                })?,
                LabelExpr::Declared { .. } => check(ViewInput::PolicyPosition)?,
                LabelExpr::Context {
                    value: ContextValue::Time,
                } => require(
                    view.inputs
                        .iter()
                        .any(|input| matches!(input, ViewInput::TimeBucket { .. })),
                    UndeclaredQueryInput,
                )?,
                LabelExpr::Context {
                    value: ContextValue::Principal,
                } => check(ViewInput::Viewer)?,

                _ => {}
            }
        }
        for input in &view.inputs {
            match *input {
                ViewInput::ThroughField { ref field, target } => {
                    relations.extend([field.relation, target]);
                }
                ViewInput::Relation { relation } => {
                    relations.insert(relation);
                }
                ViewInput::BindingRelation { relation, input } => {
                    relations.insert(relation);
                    if mirrors.contains(&input) {
                        check(ViewInput::MirrorPosition { input })?;
                    }
                }
                ViewInput::Binding { input } => {
                    if mirrors.contains(&input) {
                        check(ViewInput::MirrorPosition { input })?;
                    }
                    if let Some(&relation) = bindings.get(&input) {
                        check(ViewInput::BindingRelation { input, relation })?;
                    }
                }
                ViewInput::View { view: other } => require(
                    self.plan.views[&other].inputs.is_subset(&view.inputs),
                    UndeclaredQueryInput,
                )?,
                _ => {}
            }
        }
        if !relations.is_empty()
            || view
                .inputs
                .iter()
                .any(|v| matches!(v, ViewInput::Binding { .. } | ViewInput::Members { .. }))
        {
            check(ViewInput::PolicyPosition)?;
            check(ViewInput::GrantPosition)?;
        }
        for relation in relations {
            if expiring.contains(&relation) {
                check(ViewInput::NextExpiry { relation })?;
            }
            for &field in self.plan.relations[&relation].fields.keys() {
                check(ViewInput::Override {
                    field: FieldUse { relation, field },
                })?;
            }
        }
        Ok(())
    }
}

#[test]
fn correspondence_pairs_sources_in_order_and_checks_their_metadata() {
    let edge = |n| QueryEdge {
        node: NodeId(n),
        row_type: TypeId(3),
    };
    let project = |n, first| Operator::Project {
        from: edge(n),
        sources: vec![edge(n + 2), edge(n + 1)],
        arguments: Vec::new(),
        function: FunctionId(2),
        filter: true,
        first,
    };
    let mut pending = Vec::new();
    assert!(corresponding(
        &project(1, true),
        &project(4, true),
        &mut pending
    ));
    assert_eq!(
        pending,
        [
            (NodeId(1), NodeId(4)),
            (NodeId(3), NodeId(6)),
            (NodeId(2), NodeId(5))
        ]
    );
    assert!(!corresponding(
        &project(1, true),
        &project(4, false),
        &mut Vec::new()
    ));

    let search = |n, index| Operator::IndexedSearch {
        sources: vec![IndexedSearchSource {
            from: edge(n),
            index: SearchIndexId(index),
            parts: vec![],
            project: None,
        }],
        target: QueryArgument::Constant { id: ConstantId(7) },
        rows: TypeId(3),
        function: FunctionId(2),
        site: SiteId([1; 32]),
    };
    pending.clear();
    assert!(corresponding(&search(8, 2), &search(1, 2), &mut pending));
    assert_eq!(pending, [(NodeId(8), NodeId(1))]);
    assert!(!corresponding(
        &search(8, 2),
        &search(1, 3),
        &mut Vec::new()
    ));
}
