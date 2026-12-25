//! Changes to the queries, views, templates, events, rules, labels and
//! bindings of a plan.

use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::PlanRejection;

use super::{
    Mutant, Mutation,
    declarations::{
        CERTIFIED, CONFIRM, COPY, FRAME, PAGE, PRESS, ROW, RULE, SCREEN, SELECTOR, TEXT_HOLE,
    },
};
use crate::schema::{
    CHILD, CLAIM, COUNT, FILTERED, ITEMS, NEAREST, OPEN_INPUT, RECEIVE, REQUEST, SCAN, SEARCH,
};

pub const MUTATIONS: &[Mutation] = &[
    // Queries
    ("a scan of a missing relation", |m| {
        let relation = RelationId(99);
        let query = m.key(|plan| &plan.queries);
        m.plan.queries.get_mut(&query)?.nodes[0].operator = Operator::Scan { relation };
        Some(PlanRejection::UnknownRelation(relation))
    }),
    ("a scan that yields another row", |m| {
        let query = m.key(|plan| &plan.queries);
        m.plan.queries.get_mut(&query)?.nodes[0].row_type = m.types.signed;
        Some(PlanRejection::QueryOperatorType)
    }),
    ("a node that reads itself", |m| {
        source(m)?.node = NodeId(1);
        Some(PlanRejection::QueryDependencyOrder)
    }),
    ("an edge of another row type", |m| {
        let row = m.types.signed;
        source(m)?.row_type = row;
        Some(PlanRejection::QueryEdgeType)
    }),
    ("an output of another row type", |m| {
        m.plan.queries.get_mut(&PAGE)?.output.row_type = m.types.signed;
        Some(PlanRejection::QueryEdgeType)
    }),
    ("a search of a missing index", |m| {
        let missing = SearchIndexId(99);
        let query = *m.choices.pick(&[SEARCH, NEAREST]);
        match &mut m.plan.queries.get_mut(&query)?.nodes[1].operator {
            Operator::TextSearch { index, .. } | Operator::Nearest { index, .. } => {
                *index = missing;
            }
            _ => return None,
        }
        Some(PlanRejection::UnknownIndex(missing))
    }),
    ("two query parameters with one identifier", |m| {
        let parameter = m.plan.queries[&SEARCH].parameters[0].clone();
        let page = m.plan.queries.get_mut(&PAGE)?;
        page.parameters = vec![parameter.clone(), parameter];
        Some(PlanRejection::InvalidParameter)
    }),
    ("a window without a total order", |m| {
        window(m)?.order.pop();
        Some(PlanRejection::QueryOrder)
    }),
    ("an incremental window in an order without an index", |m| {
        window(m)?.order[0].direction = Direction::Descending;
        Some(PlanRejection::QueryIncremental)
    }),
    ("an identity from a missing node", |m| {
        let query = m.key(|plan| &plan.queries);
        m.plan.queries.get_mut(&query)?.identity = ElementIdentity::Input { from: NodeId(9) };
        Some(PlanRejection::QueryIdentity)
    }),
    ("a query that skips rows its relation keeps", |m| {
        let query = m.key(|plan| &plan.queries);
        m.plan.queries.get_mut(&query)?.row_set_mode = RowSetMode::Skip;
        Some(PlanRejection::QueryRowSetMode)
    }),
    ("an undeclared dependency on the viewer", |m| {
        let query = m.key(|plan| &plan.queries);
        let inputs = &mut m.plan.queries.get_mut(&query)?.inputs;
        inputs.insert(ViewInput::Viewer);
        Some(PlanRejection::QueryViewerDependency)
    }),
    ("a query without its input", |m| {
        let query = m.key(|plan| &plan.queries);
        m.plan.queries.get_mut(&query)?.inputs.clear();
        Some(PlanRejection::UndeclaredQueryInput)
    }),
    // Views and exports
    ("a view without its query's input", |m| {
        let view = m.key(|plan| &plan.views);
        m.plan.views.get_mut(&view)?.inputs.clear();
        Some(PlanRejection::UndeclaredQueryInput)
    }),
    ("a view of a missing query", |m| {
        let query = QueryId(99);
        let view = m.key(|plan| &plan.views);
        m.plan.views.get_mut(&view)?.query = query;
        Some(PlanRejection::UnknownQuery(query))
    }),
    ("a view of another row type", |m| {
        let view = m.key(|plan| &plan.views);
        m.plan.views.get_mut(&view)?.row_type = m.types.signed;
        Some(PlanRejection::ViewType)
    }),
    ("an export of another row type", |m| {
        m.plan.interface.outputs.get_mut(&SCREEN)?.row_type = m.types.signed;
        Some(PlanRejection::ViewType)
    }),
    ("a view with a missing template", |m| {
        let template = TemplateId(99);
        let view = m.key(|plan| &plan.views);
        m.plan.views.get_mut(&view)?.template = Some(template);
        Some(PlanRejection::UnknownTemplate(template))
    }),
    ("a template of a missing view", |m| {
        let view = ViewId(99);
        let template = *m.choices.pick(&[FRAME, ROW]);
        m.plan.templates.get_mut(&template)?.view = view;
        Some(PlanRejection::UnknownView(view))
    }),
    // Templates and events
    ("a node with a missing hole", |m| {
        let hole = *m.choices.pick(&[TEXT_HOLE, SELECTOR]);
        m.plan.templates.get_mut(&FRAME)?.holes.remove(&hole);
        Some(PlanRejection::UnknownHole(hole))
    }),
    ("a hole for a missing field", |m| {
        let field = FieldId(99);
        let hole = *m.choices.pick(&[TEXT_HOLE, SELECTOR]);
        let holes = &mut m.plan.templates.get_mut(&FRAME)?.holes;
        holes.get_mut(&hole)?.field = field;
        Some(PlanRejection::UnknownField(field))
    }),
    ("an element with a disallowed tag", |m| {
        let TemplateNode::Element { tag, .. } = child(m, 1)? else {
            return None;
        };
        *tag = "script".into();
        Some(PlanRejection::InvalidTemplate)
    }),
    ("a region that lacks an arm", |m| {
        let TemplateNode::Region { default, .. } = child(m, 3)? else {
            return None;
        };
        *default = None;
        Some(PlanRejection::InvalidTemplate)
    }),
    ("a list without element identity", |m| {
        let TemplateNode::List { key, .. } = child(m, 4)? else {
            return None;
        };
        *key = ElementIdentity::Untraced;
        Some(PlanRejection::QueryIdentity)
    }),
    ("a second copy of a reviewed template", |m| {
        let copy = m.plan.templates[&FRAME].clone();
        m.plan.templates.insert(TemplateId(99), copy);
        Some(PlanRejection::DuplicateReviewedTemplate)
    }),
    ("an event without a required argument", |m| {
        let control = 1 + m.choices.below(2);
        event(m, control)?.arguments.remove(&FieldId(0));
        Some(PlanRejection::InvalidEventBinding)
    }),
    ("an argument the reviewed control does not show", |m| {
        let EventBindingTarget::Reviewed {
            node, discloses, ..
        } = &mut event(m, 2)?.target
        else {
            return None;
        };
        discloses.clear();
        Some(PlanRejection::UndisclosedArgument(FRAME, *node))
    }),
    ("a reviewed handler on an ordinary control", |m| {
        let binding = event(m, 1)?;
        binding.target = EventBindingTarget::Handler { handler: CONFIRM };
        binding.prediction = Prediction::Predict {
            holes: PlanKeys::new(),
        };
        Some(PlanRejection::EventPrediction)
    }),
    ("an event for a missing handler", |m| {
        let handler = HandlerId(99);
        event(m, 1)?.target = EventBindingTarget::Handler { handler };
        Some(PlanRejection::UnknownHandler(handler))
    }),
    ("an event handle for a number", |m| {
        event(m, 1)?.arguments.insert(
            FieldId(0),
            EventArgument::Handle {
                name: "count".into(),
            },
        );
        Some(PlanRejection::InvalidReferenceOrigin)
    }),
    ("a lookup the handler does not read", |m| {
        let control = 1 + m.choices.below(2);
        event(m, control)?.lookups.push(EventLookup {
            query: SCAN,
            parameters: PlanTable::new(),
        });
        Some(PlanRejection::EventLookups)
    }),
    ("a session read of a shared field", |m| {
        let control = 1 + m.choices.below(2);
        event(m, control)?.session_reads.insert(FieldUse {
            relation: ITEMS,
            field: COUNT,
        });
        Some(PlanRejection::EventSessionReads)
    }),
    ("a prediction of a handler that sends", |m| {
        event(m, 1)?.prediction = Prediction::Predict {
            holes: PlanKeys::new(),
        };
        Some(PlanRejection::EventPrediction)
    }),
    ("a wrong mark for a handler with bindings", |m| {
        let handler = m.key(|plan| &plan.handlers);
        m.plan.handlers.get_mut(&handler)?.bound ^= true;
        Some(PlanRejection::InvalidBoundHandler(handler))
    }),
    ("a reviewed writer without its policy", |m| {
        m.plan.interface.reviewed_writers.insert(COPY);
        Some(PlanRejection::InvalidPolicy)
    }),
    // Handlers, rules and effects
    ("a handler that exports a missing verb", |m| {
        let verb = VerbId(99);
        let handler = m.key(|plan| &plan.handlers);
        m.plan.handlers.get_mut(&handler)?.exported_verb = Some(verb);
        Some(PlanRejection::UnknownVerb(verb))
    }),
    ("a handler with a pure function", |m| {
        let handler = *m.choices.pick(&[RECEIVE, CONFIRM]);
        let function = m.plan.handlers[&handler].function;
        m.function(function).kind = FunctionKind::Pure;
        Some(PlanRejection::InvalidFunctionKind)
    }),
    ("a handler with another result", |m| {
        let handler = m.key(|plan| &plan.handlers);
        m.plan.handlers.get_mut(&handler)?.result = m.types.occurrence;
        Some(PlanRejection::FunctionSignature)
    }),
    ("a rule without fuel", |m| {
        m.plan.rules.get_mut(&RULE)?.budget.fuel = 0;
        Some(PlanRejection::InvalidRule)
    }),
    ("a rule whose handler takes another row", |m| {
        m.plan.rules.get_mut(&RULE)?.handler = *m.choices.pick(&[RECEIVE, PRESS]);
        Some(PlanRejection::InvalidRule)
    }),
    ("a rule that a missing view demands", |m| {
        let view = ViewId(99);
        m.plan.rules.get_mut(&RULE)?.trigger = RuleTrigger::Demand { view };
        Some(PlanRejection::UnknownView(view))
    }),
    ("an effect without a sink", |m| {
        m.plan.effects.get_mut(&REQUEST)?.sink = "".into();
        Some(PlanRejection::InvalidBinding)
    }),
    ("an effect response its receiver does not take", |m| {
        m.plan.effects.get_mut(&REQUEST)?.response = m.types.item;
        Some(PlanRejection::FunctionSignature)
    }),
    // Sub-plans
    ("a sub-plan that is not installed", |m| {
        let hash = PlanHash([9; 32]);
        m.plan.sub_plans.get_mut(&CHILD)?.target = SubPlanTarget::Plan { hash };
        Some(PlanRejection::UnknownPlan(hash))
    }),
    ("a sub-plan binding of another type", |m| {
        let ty = m.types.bool;
        let constant = ConstantId(m.plan.constants.len() as u32);
        m.plan.constants.push(Constant::Value {
            ty,
            value: Literal::Bool { value: true },
        });
        let bindings = &mut m.plan.sub_plans.get_mut(&CHILD)?.bindings;
        bindings.insert(OPEN_INPUT, Binding::Constant { constant });
        Some(PlanRejection::InvalidBinding)
    }),
    // Labels
    ("a label on a missing node", |m| {
        let query = m.key(|plan| &plan.queries);
        m.plan.labels.insert(
            LabelTarget::ElementExistence {
                query,
                node: NodeId(9),
            },
            LabelExpr::Dynamic,
        );
        Some(PlanRejection::InvalidLabelTarget)
    }),
    ("a sink label on another instruction", |m| {
        let function = m.plan.effects[&REQUEST].request;
        let site = InstructionSite {
            function,
            block_path: vec![],
            instruction: 0,
        };
        m.plan
            .labels
            .insert(LabelTarget::SinkValue { site }, LabelExpr::Dynamic);
        Some(PlanRejection::InvalidLabelTarget)
    }),
    ("a label with a missing policy", |m| {
        let policy = PolicyId(99);
        let view = m.key(|plan| &plan.views);
        m.plan.views.get_mut(&view)?.label = LabelExpr::Declared { policy };
        Some(PlanRejection::UnknownPolicy(policy))
    }),
    ("a label with a missing parameter", |m| {
        let parameter = ParameterId(99);
        let function = m.choices.below(m.plan.functions.len());
        m.plan.functions[function].result_label = LabelExpr::Param { parameter };
        Some(PlanRejection::InvalidLabelParameter(parameter))
    }),
    ("a write ceiling below the written label", |m| {
        let items = m.plan.relations.get_mut(&ITEMS)?;
        items.policies.write_ceiling = Some(CLAIM);
        Some(PlanRejection::UnderivableFlow)
    }),
    ("a result label that asserts integrity", |m| {
        let request = m.plan.effects[&REQUEST].request;
        m.function(request).result_label = LabelExpr::Declared { policy: CERTIFIED };
        Some(PlanRejection::UnderivableFlow)
    }),
];

/// Returns the edge into the second node of a query that has one.
fn source<'a>(m: &'a mut Mutant<'_>) -> Option<&'a mut QueryEdge> {
    let query = *m.choices.pick(&[SEARCH, NEAREST, FILTERED, PAGE]);
    match &mut m.plan.queries.get_mut(&query)?.nodes[1].operator {
        Operator::TextSearch { from, .. }
        | Operator::Nearest { from, .. }
        | Operator::Filter { from, .. }
        | Operator::Window { from, .. } => Some(from),
        _ => None,
    }
}

fn window<'a>(m: &'a mut Mutant<'_>) -> Option<&'a mut Window> {
    match &mut m.plan.queries.get_mut(&PAGE)?.nodes[1].operator {
        Operator::Window { spec, .. } => Some(spec),
        _ => None,
    }
}

fn child<'a>(m: &'a mut Mutant<'_>, index: usize) -> Option<&'a mut TemplateNode> {
    let TemplateNode::Fragment { children } = &mut m.plan.templates.get_mut(&FRAME)?.root else {
        return None;
    };
    children.get_mut(index)
}

/// Returns the event of the ordinary control, 1, or the reviewed one, 2.
fn event<'a>(m: &'a mut Mutant<'_>, control: usize) -> Option<&'a mut EventBinding> {
    let TemplateNode::Element { events, .. } = child(m, control)? else {
        return None;
    };
    events.values_mut().next()
}
