//! Interfaces, bindings, templates, and portable label references.

mod guest;
use super::{effects::*, imports::name_work, query::QueryCheck, reasons::*, schema::scan_work, *};
use commonfabric_core_oplib::numeric::{is_finite_decimal, is_unit_decimal};

#[derive(Clone, Copy)]
enum LabelParameters<'a> {
    Positional(usize),
    Query(&'a [Parameter]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EventSource {
    Element,
    File,
    Principal,
    Guest,
}

/// The argument fields that hold a value which the event sends, with its name.
fn payloads(event: &EventBinding) -> impl Iterator<Item = (FieldId, &Text)> {
    event
        .arguments
        .iter()
        .filter_map(|(&field, argument)| match argument {
            EventArgument::Payload { name } => Some((field, name)),
            _ => None,
        })
}

/// One template with the results of two searches that its events share.
struct Scene<'t> {
    id: TemplateId,
    template: &'t TemplateDef,
    /// The row type of the template's view.
    row: TypeId,
    /// The reviewed events by node.
    sites: PlanTable<u32, ReviewedSite<'t>>,
    /// The holes that a reviewed event can disclose.
    shown: PlanKeys<HoleId>,
}

impl Schema<'_> {
    /// Checks what a plan declares to other plans, and returns the handlers
    /// that a sub-plan binds.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn bindings(&self) -> Check<PlanKeys<HandlerId>> {
        let mut bound = PlanKeys::new();
        self.exports()?;
        for (field, input) in &self.plan.interface.ref_inputs {
            let def = self.input(*input)?;
            self.charge(self.plan.interface.provides.len())?;
            let compatible = self
                .plan
                .interface
                .provides
                .values()
                .filter_map(|contract| contract.inputs.get(field))
                .any(|input| {
                    if input.ty.ty == def.ty {
                        return true;
                    }
                    let Ok(TypeDef::Reference {
                        kind: RefKind::Writable { row_type, field },
                    }) = self.ty(input.ty.ty)
                    else {
                        return false;
                    };
                    self.row_field(*row_type, *field)
                        .is_ok_and(|v| v.ty == def.ty)
                });
            require(compatible, InvalidBinding)?;
        }
        for (site, field) in &self.plan.interface.ref_outputs {
            let SubPlanTarget::Reference { interface } = self.sub_plan(*site)?.target else {
                return Err(InvalidBinding);
            };
            let output = self
                .interface(interface)?
                .outputs
                .get(field)
                .ok_or(InvalidBinding)?;
            require(
                self.plan.interface.ref_sites.contains_key(site)
                    && matches!(self.ty(output.ty.ty)?, TypeDef::String),
                InvalidBinding,
            )?;
        }
        let mut writers = PlanKeys::new();
        for policy in self.plan.policies.values() {
            for clause in policy.authorized_writers.iter().flat_map(|w| &w.clauses) {
                for atom in &clause.alternatives {
                    if atom.kind == atom_kind::REVIEWED_HANDLER {
                        writers.insert(self.writer_id(atom).ok_or(InvalidPolicy)?);
                    }
                }
            }
        }
        for (&id, captures) in &self.plan.interface.verb_captures {
            let sub = self.sub_plan(id)?;
            let SubPlanTarget::Reference { interface } = sub.target else {
                return Err(InvalidBinding);
            };
            require(
                !captures.is_empty() && sub.mode == SubPlanMode::Once,
                InvalidBinding,
            )?;
            for (&input, capture) in captures {
                let field = self
                    .interface(interface)?
                    .inputs
                    .get(&ExportFieldId(input.0))
                    .ok_or(InvalidBinding)?;
                let h = self.durable_handler(capture.handler)?;
                require(
                    h.state.values().any(|&i| i == capture.input)
                        && matches!(
                            self.reference(self.input(capture.input)?.ty)?,
                            RefKind::RowRef { .. }
                        )
                        && self.signature_ref(&[h.argument_row_type], h.result, true)?
                            == field.ty.ty
                        && !sub.bindings.contains_key(&input),
                    InvalidBinding,
                )?;
                bound.insert(capture.handler);
            }
        }
        for sub in self.plan.sub_plans.values() {
            let row = match sub.mode {
                SubPlanMode::Once => None,
                SubPlanMode::NewSpace => {
                    require(
                        matches!(sub.target, SubPlanTarget::Plan { .. }) && sub.bindings.is_empty(),
                        InvalidBinding,
                    )?;
                    None
                }
                SubPlanMode::PerRow { query } => {
                    // Each row mounts a child of its own, also in a listing.
                    require(!self.reads_room(query)?, InvalidBinding)?;
                    let query = self.query(query)?;
                    require(query.identity != ElementIdentity::Untraced, QueryIdentity)?;
                    Some(query.output.row_type)
                }
            };
            self.sub_bindings(sub, &sub.bindings, row, &mut bound)?;
        }
        if !self.predecessor && !self.plan.interface.reviewed_writers.is_empty() {
            let mut hashes = Vec::new();
            for template in self
                .plan
                .templates
                .values()
                .filter(|t| t.has_reviewed_event())
            {
                hashes.push(template_hash(template).map_err(|_| InvalidTemplate)?);
            }
            let count = hashes.len();
            require(
                hashes.into_iter().collect::<PlanKeys<_>>().len() == count,
                DuplicateReviewedTemplate,
            )?;
        }
        if !self.predecessor || writers != self.plan.interface.reviewed_writers {
            for (&id, handler) in &self.plan.handlers {
                if handler.bound
                    && (!self.gestures(id).is_empty() || self.plan.reviews_membership(id))
                {
                    writers.insert(id);
                }
            }
        }
        require(
            writers == self.plan.interface.reviewed_writers,
            InvalidPolicy,
        )?;
        for (&id, handler) in &self.plan.handlers {
            if !handler.bound {
                self.durable_handler(id)?;
            }
        }
        Ok(bound)
    }

    /// Checks the pages. `bound` holds the handlers that a sub-plan binds.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn templates(&self, mut bound: PlanKeys<HandlerId>) -> Check<editors::Editors> {
        let mut editors = editors::Editors::default();
        let drawings = self.drawings()?;
        for (&template_id, template) in &self.plan.templates {
            let view = self.view(template.view)?;
            for hole in template.holes.values() {
                let ty = self.row_field(view.row_type, hole.field)?;
                self.binding_type(hole.ty, ty)?;
                let ty = self.ty(hole.ty)?;
                let file = match ty {
                    TypeDef::Optional { value } => self.ty(*value)?,
                    ty => ty,
                } == &TypeDef::Blob;
                // An optional file can have another sink: a guest binding has
                // its own, and the display check refuses a file as an address.
                require(
                    if hole.sink == SinkClass::BlobSource {
                        file
                    } else {
                        ty != &TypeDef::Blob
                    },
                    InvalidTemplate,
                )?;
                match hole.sink {
                    SinkClass::InsideLink => self.link_type(hole.ty, true, true)?,
                    SinkClass::OutsideLink | SinkClass::Title => {
                        self.link_type(hole.ty, false, true)?
                    }
                    _ => (),
                }
                if let SinkClass::Trusted { policy } = hole.sink {
                    self.policy(policy)?;
                }
            }
            let scene = Scene {
                id: template_id,
                template,
                row: view.row_type,
                sites: template.reviewed_sites(),
                shown: template.root.shown_holes(),
            };
            self.access_disclosures(template, &scene.sites)?;
            self.template_node(
                &scene,
                &template.root,
                &mut editors,
                &mut bound,
                &mut PlanTable::new(),
                drawings.contains(&template_id),
            )?;
        }
        for (&id, handler) in &self.plan.handlers {
            require(
                handler.bound == bound.contains(&id),
                InvalidBoundHandler(id),
            )?;
        }
        editors.finish();
        Ok(editors)
    }

    // Releasing a link or part replaces the column in every row of the view. No other
    // consumer may see the replacement or the original destination.
    pub(super) fn display_columns(&self) -> Check<PersonInputs> {
        let mut inputs = PersonInputs::new();
        let mut escaped = PlanSet::new();
        let mut indirect = false;
        let mut bindings = Vec::new();
        for sub in self.plan.sub_plans.values() {
            bindings.extend(sub.bindings.values().map(|b| (None, b)));
        }
        for captures in self.plan.interface.verb_captures.values() {
            for capture in captures.values() {
                escaped.insert(capture.handler);
            }
        }
        let mut reserved = PlanSet::new();
        let mut reserved_views = PlanSet::new();
        let display = |sink: &SinkClass| {
            matches!(
                sink,
                SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
            )
        };
        let mut members = PlanSet::new();
        let mut addresses = PlanSet::new();
        for (&id, template) in &self.plan.templates {
            let mut title = false;
            for node in template.root.sites() {
                if let TemplateNode::MemberView { member, .. } = node {
                    require(template.holes.contains_key(member), UnknownHole(*member))?;
                    members.insert((id, *member));
                }
            }
            for (&key, hole) in &template.holes {
                let column = (template.view, hole.field);
                if members.contains(&(id, key)) {
                    // Arms of a conditional event share the element's children.
                    require(!display(&hole.sink), InvalidTemplate)?;
                    addresses.insert(column);
                    reserved_views.insert(template.view);
                } else if display(&hole.sink) {
                    reserved_views.insert(template.view);
                    require(reserved.insert(column), InvalidTemplate)?;
                    if hole.sink == SinkClass::Title {
                        require(!title, InvalidTemplate)?;
                        title = true;
                    }
                }
            }
        }
        for column in addresses {
            require(reserved.insert(column), InvalidTemplate)?;
        }
        let ordinary = |view, field| require(!reserved.contains(&(view, field)), InvalidTemplate);
        for (&template_id, template) in &self.plan.templates {
            let mut shortcuts = PlanKeys::new();
            let mut paired = PlanKeys::new();
            let view = template.view;
            for (&key, hole) in &template.holes {
                if !display(&hole.sink) && !members.contains(&(template_id, key)) {
                    ordinary(view, hole.field)?;
                }
            }
            let check =
                |id: &HoleId| ordinary(view, template.holes.get(id).ok_or(UnknownHole(*id))?.field);
            let mut nodes = vec![&template.root];
            let mut bind = |binding| bindings.push((Some(view), binding));
            while let Some(node) = nodes.pop() {
                let events = match node {
                    TemplateNode::Element {
                        children,
                        events,
                        attributes,
                        ..
                    }
                    | TemplateNode::Component {
                        children,
                        events,
                        properties: attributes,
                        ..
                    } => {
                        nodes.extend(children);
                        for attr in attributes.values() {
                            if let Some(hole) = attr.hole() {
                                require(!members.contains(&(template_id, hole)), InvalidTemplate)?;
                                require(
                                    template
                                        .holes
                                        .get(&hole)
                                        .is_some_and(|h| h.sink != SinkClass::Title),
                                    InvalidTemplate,
                                )?;
                            }
                        }
                        events
                    }
                    TemplateNode::Guest { frame, events } => {
                        for id in frame.bindings.iter().filter_map(|b| b.hole) {
                            check(&id)?;
                        }
                        events
                    }
                    TemplateNode::Fragment { children } => {
                        nodes.extend(children);
                        continue;
                    }
                    TemplateNode::Region {
                        selector,
                        arms,
                        default,
                    } => {
                        check(selector)?;
                        // Region arms read the enclosing row without a new projection.
                        for &arm in arms.values().chain(default) {
                            require(
                                self.template(arm)?.view == view
                                    && !(self.plan.interface.presentations.contains_key(&view)
                                        && self.view(view)?.template == Some(arm)),
                                InvalidTemplate,
                            )?;
                        }
                        continue;
                    }
                    TemplateNode::MemberView { .. } => continue,
                    TemplateNode::Hole { hole: selector } => {
                        check(selector)?;
                        continue;
                    }
                    TemplateNode::List {
                        view, window, item, ..
                    } => {
                        let item = self.template(*item)?;
                        require(
                            item.view == *view
                                && (!self.plan.interface.presentations.contains_key(view)
                                    || self.plan.web_member_template(template.view)
                                        == Some(template_id)),
                            InvalidTemplate,
                        )?;
                        for key in &window.order {
                            if let OrderColumn::Field { field } = key.column {
                                ordinary(*view, field)?;
                            }
                        }
                        continue;
                    }
                    TemplateNode::Application {
                        bindings: args,
                        sub_plan,
                    } => {
                        args.values().for_each(&mut bind);
                        if let Some(reference) = self.plan.interface.ref_sites.get(sub_plan) {
                            bind(reference);
                        }
                        // Captured verbs name their owner by input ID. The
                        // application overrides the site's default bindings.
                        let defaults = &self.sub_plan(*sub_plan)?.bindings;
                        self.charge(defaults.len())?;
                        for (input, binding) in defaults {
                            if !args.contains_key(input) {
                                bind(binding);
                            }
                        }
                        continue;
                    }
                    TemplateNode::Text { .. } => continue,
                };
                for (name, event) in events {
                    // The signature covers captures and guest messages too.
                    // Only an unambiguous control value can attest a copy.
                    if let EventBindingTarget::Handler { handler }
                    | EventBindingTarget::Reviewed { handler, .. }
                    | EventBindingTarget::VerbRef {
                        reference: Binding::Verb { handler, .. },
                    } = &event.target
                    {
                        if self.plan.interface.reviewed_writers.contains(handler)
                            && !matches!(event.target, EventBindingTarget::Reviewed { .. })
                        {
                            require(
                                event.prediction == Prediction::ConfirmedOnly,
                                EventPrediction,
                            )?;
                            shortcuts.insert(*handler);
                        }
                        // Where the event of a text control holds its text.
                        let entered: Option<&[u8]> = match node {
                            TemplateNode::Element { tag, .. }
                            | TemplateNode::Component { component: tag, .. } => {
                                match (tag.index_key(), name.index_key()) {
                                    (b"input" | b"textarea", b"input" | b"change")
                                    | (
                                        b"cf-input" | b"cf-textarea",
                                        b"cf-input" | b"cf-change" | b"cf-submit",
                                    ) => Some(b"value"),
                                    (b"cf-message-input", b"cf-send") => Some(b"message"),
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        for (&field, arg) in &event.arguments {
                            let key = (*handler, field);
                            let person = matches!(
                                arg,
                                EventArgument::Payload { name } if Some(name.index_key()) == entered
                            );
                            let allowed = person && inputs.get(&key).copied().unwrap_or(true);
                            inputs.insert(key, allowed);
                        }
                    }
                    for arg in event
                        .arguments
                        .values()
                        .chain(event.lookups.iter().flat_map(|l| l.parameters.values()))
                    {
                        match arg {
                            EventArgument::Column { field } => ordinary(view, *field)?,
                            EventArgument::Compute { function }
                                if reserved_views.contains(&view) =>
                            {
                                self.check_display_compute(view, *function, &reserved)?;
                            }
                            _ => {}
                        }
                    }
                    match &event.target {
                        EventBindingTarget::VerbRef {
                            reference: Binding::Verb { state, .. },
                        } => {
                            state.values().for_each(&mut bind);
                        }
                        EventBindingTarget::VerbRef { reference } => {
                            // An indirect verb has no statically known local target.
                            indirect = true;
                            bind(reference);
                        }
                        EventBindingTarget::FieldRef { reference } => bind(reference),
                        EventBindingTarget::Reviewed {
                            handler, discloses, ..
                        } => {
                            paired.insert(*handler);
                            for id in discloses {
                                check(id)?;
                            }
                        }
                        _ => {}
                    }
                    if let Prediction::Predict { holes } = &event.prediction {
                        for id in holes {
                            require(!members.contains(&(template_id, *id)), InvalidTemplate)?;
                            require(
                                template
                                    .holes
                                    .get(id)
                                    .is_some_and(|h| h.sink != SinkClass::Title),
                                InvalidTemplate,
                            )?;
                        }
                    }
                }
            }
            // A second, ordinary binding can demonstrate refusal. The
            // paired control must belong to this same template.
            require(shortcuts.is_subset(&paired), InvalidEventBinding)?;
        }
        while let Some((view, binding)) = bindings.pop() {
            self.charge(1)?;
            match binding {
                Binding::Column { field } | Binding::FieldRef { row: field, .. } => {
                    if let Some(view) = view {
                        ordinary(view, *field)?;
                    }
                }
                Binding::Compute { function } => {
                    if let Some(view) = view
                        && reserved_views.contains(&view)
                    {
                        self.check_display_compute(view, *function, &reserved)?;
                    }
                }
                Binding::Query { captured, .. } => {
                    bindings.extend(captured.values().map(|b| (view, b)));
                }
                Binding::Verb { handler, state } => {
                    escaped.insert(*handler);
                    bindings.extend(state.values().map(|b| (view, b)));
                }
                _ => {}
            }
        }
        inputs.retain(|(id, _), _| !indirect && !escaped.contains(id));
        Ok(inputs)
    }

    /// Checks row projections in nested arms and callees. Slot numbers are
    /// block-local, so an alias of the view row can occupy any slot.
    fn check_display_compute(
        &self,
        view: ViewId,
        function: FunctionId,
        reserved: &PlanSet<(ViewId, FieldId)>,
    ) -> Check {
        let row_type = self.view(view)?.row_type;
        let result = self.function_signature(function)?.1;
        let mut seen_types = PlanSet::new();
        let mut stack = vec![result];
        while let Some(ty) = stack.pop() {
            if !seen_types.insert(ty) {
                continue;
            }
            self.charge(1)?;
            require(ty != row_type, InvalidTemplate)?;
            schema::visit_types(self.ty(ty)?, |child| {
                stack.push(child);
                Ok(())
            })?;
        }
        let mut seen = PlanSet::new();
        let mut functions = vec![function];
        while let Some(id) = functions.pop() {
            if !seen.insert(id) {
                continue;
            }
            let function = self.function(id)?;
            self.charge(1 + function.calls.len())?;
            functions.extend(function.calls.iter().copied());
            let mut blocks = vec![&function.body];
            while let Some(block) = blocks.pop() {
                self.charge(1 + block.parameters.len() + block.instructions.len())?;
                let mut types = block.parameters.clone();
                for instruction in &block.instructions {
                    match &instruction.operation {
                        Operation::RowGet { row, field }
                            if types.get(row.0 as usize) == Some(&row_type) =>
                        {
                            require(!reserved.contains(&(view, *field)), InvalidTemplate)?;
                        }
                        Operation::Block { arm } => blocks.push(&arm.body),
                        Operation::If { yes, no, .. } => blocks.extend([&yes.body, &no.body]),
                        Operation::Loop { body, .. } => blocks.push(body),
                        Operation::Switch { arms, default, .. } => {
                            blocks.extend(arms.values().chain(default.as_deref()).map(|a| &a.body));
                        }
                        _ => {}
                    }
                    types.extend(instruction.result);
                }
            }
        }
        Ok(())
    }

    fn text_binding(&self, input: InputId) -> Check<bool> {
        let (row, field, writable) = match *self.reference(self.input(input)?.ty)? {
            RefKind::FieldRef { row_type, field } => (row_type, field, false),
            RefKind::Writable { row_type, field } => (row_type, field, true),
            _ => return Err(InvalidBinding),
        };
        let relations = self.relations_for(row)?;
        require(!relations.is_empty(), InvalidBinding)?;
        for id in relations {
            require(
                self.relation(*id)?
                    .fields
                    .get(&field)
                    .is_some_and(|f| f.storage == StorageClass::CollaborativeText),
                InvalidBinding,
            )?;
        }
        Ok(writable)
    }

    fn link_type(&self, mut ty: TypeId, inside: bool, optional: bool) -> Check {
        if optional && let TypeDef::Optional { value } = self.ty(ty)? {
            ty = *value;
        }
        require(
            if inside {
                matches!(
                    self.ty(ty)?,
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. } | RefKind::Instance { .. }
                    }
                )
            } else {
                self.ty(ty)? == &TypeDef::String
            },
            InvalidTemplate,
        )
    }

    /// Checks that `names` gives each argument of a row its own name.
    fn argument_names(&self, row: TypeId, names: &[Text]) -> Check {
        self.charge(names.len())?;
        require(
            !names.is_empty()
                && self
                    .row(row)?
                    .keys()
                    .map(|id| id.0)
                    .eq(0..names.len() as u32)
                && names.iter().collect::<PlanKeys<_>>().len() == names.len(),
            InvalidBinding,
        )
    }

    fn exports(&self) -> Check {
        let interface = &self.plan.interface;
        for (&ty, names) in &interface.record_names {
            self.charge(names.len())?;
            let TypeDef::Record { fields } = self.ty(ty)? else {
                return Err(InvalidBinding);
            };
            require(
                fields.keys().copied().eq(0..names.len() as u32)
                    && names.iter().collect::<PlanKeys<_>>().len() == names.len(),
                InvalidBinding,
            )?;
        }
        for (id, names) in &interface.verb_arguments {
            let verb = interface.verbs.get(id).ok_or(UnknownVerb(*id))?;
            self.argument_names(verb.argument_row_type, names)?;
        }
        for (id, verbs) in &interface.member_arguments {
            require(!verbs.is_empty(), InvalidBinding)?;
            for (verb, names) in verbs {
                let mut declared = [&interface.requires, &interface.provides]
                    .into_iter()
                    .filter_map(|contracts| contracts.get(id)?.verbs.get(verb))
                    .peekable();
                require(declared.peek().is_some(), UnknownVerb(*verb))?;
                for verb in declared {
                    self.argument_names(verb.argument_row_type, names)?;
                }
            }
        }
        for view in &interface.sequences {
            require(interface.outputs.contains_key(view), InvalidBinding)?;
        }
        for (&id, member) in &interface.member_inputs {
            // An instance that can be absent has no value for its export then.
            let (instance, absent) = match self.ty(self.input(member.instance)?.ty)? {
                TypeDef::Optional { value } => (*value, true),
                _ => (self.input(member.instance)?.ty, false),
            };
            let RefKind::Instance { interface } = self.reference(instance)? else {
                return Err(InvalidReferenceKind);
            };
            // The engine projects only the contracts a plan requires.
            let export = &self
                .plan
                .interface
                .requires
                .get(interface)
                .ok_or(UnknownInterface(*interface))?
                .outputs
                .get(&member.export)
                .ok_or(InvalidBinding)?
                .ty;
            let input = self.input(id)?;
            let (present, declared) = match self.ty(export.ty)? {
                TypeDef::Optional { value } => (*value, true),
                _ => (export.ty, false),
            };
            // An absent instance supplies only list inputs to the view.
            if absent {
                require(
                    matches!(self.ty(present)?, TypeDef::Array { .. }),
                    InvalidBinding,
                )?;
            }
            let optional = export.optional || absent && !declared;
            let ty = match self.ty(input.ty)? {
                TypeDef::Optional { value } if optional => *value,
                _ if optional => return Err(InvalidBinding),
                _ => input.ty,
            };
            require(
                ty == export.ty
                    && input.requires_integrity == export.requires_integrity
                    && input.wish.is_none()
                    && input.default.is_none(),
                InvalidBinding,
            )?;
        }
        if let Some(input) = interface.delegate {
            let def = self.input(input)?;
            let RefKind::Instance { interface: id } = self.reference(def.ty)? else {
                return Err(InvalidBinding);
            };
            require(
                def.wish.is_none() && interface.requires.contains_key(id),
                InvalidBinding,
            )?;
            if let Some(mount) = interface.delegate_mount {
                let view = self.view(mount)?;
                let template = self.template(view.template.ok_or(InvalidTemplate)?)?;
                require(
                    matches!(&template.root, TemplateNode::MemberView { interface, .. } if interface == id)
                        && !interface.presentations.contains_key(&mount)
                        && !interface.outputs.contains_key(&mount)
                        && !interface.queries.contains_key(&ExportQueryId(mount.0))
                        && self
                            .query(view.query)?
                            .parameters
                            .iter()
                            .all(|p| p.source != ParameterSource::Caller),
                    InvalidTemplate,
                )?;
            }
        } else {
            require(interface.delegate_mount.is_none(), InvalidBinding)?;
        }
        let mut targets = PlanKeys::new();
        for (&id, target) in &interface.presentations {
            let view = self.view(id)?;
            let parameters = &self.query(view.query)?.parameters;
            self.charge_scan(parameters.len())?;
            require(
                targets.insert(target.name())
                    && view.template.is_some()
                    && !interface.outputs.contains_key(&id)
                    && !interface.queries.contains_key(&ExportQueryId(id.0))
                    && !parameters
                        .iter()
                        .any(|p| p.source == ParameterSource::Caller),
                InvalidTemplate,
            )?;
        }
        for name in interface
            .outputs
            .values()
            .map(|e| &e.name)
            .chain(interface.queries.values().map(|e| &e.name))
            .chain(interface.verbs.values().map(|e| &e.name))
        {
            require(
                !std::iter::once(&name.current)
                    .chain(&name.former)
                    .any(|n| n.index_key().starts_with(b"[UI.")),
                InvalidBinding,
            )?;
        }
        for (&view, &input) in &interface.text_exports {
            self.text_binding(input)?;
            let output = interface.outputs.get(&view).ok_or(InvalidBinding)?;
            require(
                output.fields.len() == 1
                    && output
                        .fields
                        .values()
                        .all(|f| matches!(self.ty(f.ty.ty), Ok(TypeDef::String))),
                InvalidBinding,
            )?;
        }
        for id in &interface.listing_exports {
            require(
                interface
                    .outputs
                    .get(id)
                    .is_some_and(|out| !out.fields.is_empty()),
                InvalidBinding,
            )?;
        }
        for (&id, &node) in &interface.listing_reads {
            let query = self.query(id)?;
            require(
                query.row_set_mode == RowSetMode::Skip
                    && query.nodes.iter().all(|node| {
                        matches!(
                            node.operator,
                            Operator::Scan { .. }
                                | Operator::Window { .. }
                                | Operator::Project { .. }
                                | Operator::Map { .. }
                                | Operator::Filter { .. }
                                | Operator::Sort { .. }
                        )
                    })
                    && query.nodes.get(node.0 as usize).is_some_and(|n| {
                        matches!(self.reference(n.row_type), Ok(RefKind::RowRef { .. }))
                    }),
                QueryRowSetMode,
            )?;
            // A function may receive one row of the listing. An array of its
            // rows would let the function count without the omitted ones.
            let mut omits = vec![false; query.nodes.len()];
            omits[node.0 as usize] = true;
            for (index, node) in query.nodes.iter().enumerate() {
                let (Operator::Window { from, .. }
                | Operator::Map { from, .. }
                | Operator::Filter { from, .. }
                | Operator::Sort { from, .. }
                | Operator::Project { from, .. }) = &node.operator
                else {
                    continue;
                };
                if let Operator::Project { sources, .. } = &node.operator {
                    require(
                        sources
                            .iter()
                            .all(|edge| omits.get(edge.node.0 as usize) == Some(&false)),
                        QueryRowSetMode,
                    )?;
                }
                omits[index] |= omits.get(from.node.0 as usize) != Some(&false);
            }
        }
        for (&id, setters) in &interface.member_setters {
            let contract = self.interface(id)?;
            require(!setters.is_empty(), InvalidBinding)?;
            for (verb, setter) in setters {
                let output = contract.outputs.get(&setter.field).ok_or(InvalidBinding)?;
                let ty = match self.ty(output.ty.ty)? {
                    TypeDef::Optional { value } => *value,
                    _ => output.ty.ty,
                };
                let RefKind::Writable { row_type, field } = self.reference(ty)? else {
                    return Err(InvalidReferenceKind);
                };
                require(
                    !contract.verbs.contains_key(verb)
                        && self.row(*row_type)?.len() == 1
                        && self.row(*row_type)?.contains_key(field)
                        && setter.verb.argument_row_type == *row_type
                        && self.ty(setter.verb.result)? == &TypeDef::Unit
                        && setter.verb.caller_requirements.is_none(),
                    InvalidBinding,
                )?;
            }
        }
        // The engine checks the write policy of the field at each write, so the
        // list says nothing about who may write.
        for (control, columns) in &interface.commands {
            require(
                interface.reviewed_writers.contains(&control.handler) && !columns.is_empty(),
                InvalidPolicy,
            )?;
            for column in columns {
                let ty = self.field_use(column)?.ty;
                require(self.plan.is_text(ty), InvalidPolicy)?;
            }
        }
        for (&id, &policy) in &interface.trusted_actions {
            let policy = self.policy(policy)?;
            require(
                self.handler(id)?.exported_verb.is_some() && policy.action.is_some(),
                InvalidPolicy,
            )?;
        }
        for (&id, fields) in &interface.member_requirements {
            let h = self.handler(id)?;
            require(!fields.is_empty(), InvalidBinding)?;
            for (&arg, check) in fields {
                let field = self.row_field(h.argument_row_type, arg)?;
                let RefKind::RowRef { row_type } = self.reference(field.ty)? else {
                    return Err(InvalidBinding);
                };
                let via = self.row_field(*row_type, check.via)?;
                require(
                    !field.optional
                        && !via.optional
                        && *self.reference(via.ty)?
                            == RefKind::Instance {
                                interface: check.interface,
                            }
                        && self
                            .interface(check.interface)?
                            .outputs
                            .contains_key(&check.export),
                    InvalidBinding,
                )?;
                self.policy(check.policy)?;
            }
        }
        for (&handler, fields) in &interface.event_floors {
            let row = self.handler(handler)?.argument_row_type;
            for (&field, &policy) in fields {
                self.row_field(row, field)?;
                self.policy(policy)?;
            }
        }
        for (field, scope) in &interface.field_scopes {
            self.field_use(field)?;
            require(
                matches!(scope, Scope::PerSession | Scope::PerUser)
                    && self.relation(field.relation)?.scope == Scope::PerSpace,
                InvalidRelationShape,
            )?;
        }
        for (&id, editors) in &interface.region_editors {
            let template = self.template(id)?;
            require(
                !editors.is_empty() && self.view(template.view)?.template != Some(id),
                InvalidTemplate,
            )?;
            for (&hole, &input) in editors {
                let h = template.holes.get(&hole).ok_or(InvalidTemplate)?;
                require(
                    self.text_binding(input)?
                        && self.ty(h.ty)? == &TypeDef::String
                        && matches!(&h.sink,SinkClass::ComponentProperty{property} if property.index_key()==b"value"),
                    InvalidTemplate,
                )?;
            }
        }
        for (&view, editors) in &interface.text_editors {
            let template = self
                .view(view)?
                .template
                .and_then(|id| self.plan.templates.get(&id))
                .ok_or(InvalidTemplate)?;
            require(!editors.is_empty(), InvalidTemplate)?;
            for (&hole, &input) in editors {
                let h = template.holes.get(&hole).ok_or(InvalidTemplate)?;
                require(
                    self.text_binding(input)?
                        && self.ty(h.ty)? == &TypeDef::String
                        && matches!(&h.sink,SinkClass::ComponentProperty{property} if property.index_key()==b"value"),
                    InvalidTemplate,
                )?;
            }
        }
        for (&id, fields) in &interface.text_contracts {
            let contract = self.interface(id)?;
            require(!fields.is_empty(), InvalidBinding)?;
            for (&field, &writable) in fields {
                let expected = contract.outputs.get(&field).ok_or(InvalidBinding)?;
                require(self.ty(expected.ty.ty)? == &TypeDef::String, InvalidBinding)?;
                if interface.provides.contains_key(&id) {
                    let name = name_work(&expected.name);
                    self.charge_scan(interface.outputs.len().saturating_mul(name))?;
                    if expected.ty.optional
                        && !interface
                            .outputs
                            .values()
                            .any(|out| out.name.accepts(&expected.name))
                    {
                        continue;
                    }
                    let (&view, _) = interface
                        .outputs
                        .iter()
                        .find(|(_, out)| out.name.accepts(&expected.name))
                        .ok_or(InvalidBinding)?;
                    let input = *interface.text_exports.get(&view).ok_or(InvalidBinding)?;
                    require(self.text_binding(input)? || !writable, InvalidBinding)?;
                }
            }
        }
        for &id in &interface.opened_handlers {
            self.link_type(self.durable_handler(id)?.result, true, true)?;
        }
        for (&id, output) in &interface.outputs {
            if output.kind() == OutputKind::Title {
                require(output.fields.len() == 1, ViewType)?;
                self.link_type(
                    output.fields.values().next().ok_or(ViewType)?.ty.ty,
                    false,
                    true,
                )?;
            }
            let view = self.view(id)?;
            require(
                view.row_type == output.row_type && !self.reads_room(view.query)?,
                ViewType,
            )?;
            for field in output.fields.values() {
                require(
                    self.row_field(output.row_type, field.field)? == &field.ty,
                    ViewType,
                )?;
            }
        }
        for export in interface.queries.values() {
            let query = self.strict_query(export.query)?;
            require(
                !self.reads_room(export.query)?
                    && export.row_type == query.output.row_type
                    && export.parameters == query.parameters,
                ViewType,
            )?;
            self.work(&export.work)?;
        }
        for &handler in &interface.owner_handlers {
            self.durable_handler(handler)?;
            require(
                !interface.sender_handlers.contains(&handler),
                FunctionSignature,
            )?;
        }
        for &handler in &interface.sender_handlers {
            self.durable_handler(handler)?;
        }
        for (&id, verb) in &interface.verbs {
            let handler = self.durable_handler(verb.handler)?;
            require(
                handler.exported_verb == Some(id)
                    && handler.argument_row_type == verb.argument_row_type
                    && handler.result == verb.result,
                FunctionSignature,
            )?;
            let (params, _) = self.function_signature(handler.function)?;
            self.effect_summary(&verb.effects, params, false)?;
            cover(self, &verb.effects, &handler.effects, params, &|param| {
                Ok((1_u128 << param.0, None))
            })?;
            self.optional_policy(verb.caller_requirements)?;
            self.work(&verb.work)?;
        }
        for contract in interface
            .provides
            .values()
            .chain(interface.requires.values())
        {
            for field in contract.inputs.values().chain(contract.outputs.values()) {
                self.field_type(&field.ty)?;
                self.storable(field.ty.ty)?;
            }
            for query in contract.queries.values() {
                self.storable(query.row_type)?;
                self.parameters(&query.parameters)?;
            }
            for verb in contract.verbs.values() {
                self.row(verb.argument_row_type)?;
                self.storable(verb.argument_row_type)?;
                self.storable(verb.result)?;
                self.optional_policy(verb.caller_requirements)?;
            }
        }
        for (&query, read) in &interface.index_reads {
            let relation = self.relation(read.relation)?;
            let Some(IndexDef::Ordered { keys }) = relation.indexes.get(&read.index) else {
                return Err(QueryOrder);
            };
            require(
                declared_lookup(self.plan, query).is_some_and(|expr| {
                    expr.relation == read.relation && expr.accepts(relation, keys)
                }),
                QueryOrder,
            )?;
        }
        for (&id, work) in &interface.relation_work {
            self.relation(id)?;
            self.work(work)?;
        }
        for work in interface.relation_work_sites.values() {
            self.work(work)?;
        }
        for (&site, read) in &interface.collection_read_sites {
            if let CollectionRead::TextSearch { relations, .. }
            | CollectionRead::VectorSearch { relations, .. } = read
            {
                require(
                    interface.relation_work_sites.contains_key(&site),
                    UndeclaredRead,
                )?;
                for &relation in relations {
                    self.relation(relation)?;
                }
            }
        }
        for (&handler, reads) in &interface.collection_reads {
            let handler = self.handler(handler)?;
            for &input in reads.keys() {
                require(
                    matches!(
                        self.reference(self.input(input)?.ty)?,
                        RefKind::Collection { .. }
                            | RefKind::Members { .. }
                            | RefKind::Output { .. }
                            | RefKind::Query { .. }
                    ),
                    InvalidReferenceKind,
                )?;
                require(
                    handler.effects.reads.inputs.contains(&input)
                        || reads[&input] == CollectionRead::None,
                    UndeclaredRead,
                )?;
            }
        }
        Ok(())
    }

    fn work(&self, work: &WorkCounts) -> Check {
        for &relation in &work.relations_scanned {
            self.relation(relation)?;
        }
        Ok(())
    }

    fn binding_type(&self, actual: TypeId, expected: &FieldType) -> Check {
        require(
            actual == expected.ty
                || (expected.optional
                    && matches!(self.ty(actual)?, TypeDef::Optional { value } if *value == expected.ty)),
            InvalidBinding,
        )
    }

    fn sub_bindings(
        &self,
        sub: &SubPlanUse,
        bindings: &PlanTable<InputId, Binding>,
        row: Option<TypeId>,
        bound: &mut PlanKeys<HandlerId>,
    ) -> Check {
        match sub.target {
            SubPlanTarget::Reference { interface } => {
                let contract = self.interface(interface)?;
                for (&id, binding) in bindings {
                    let expected = &contract
                        .inputs
                        .get(&ExportFieldId(id.0))
                        .ok_or(UnknownInput(id))?
                        .ty;
                    let actual = self.binding(binding, row, bound)?;
                    if let (
                        TypeDef::Reference {
                            kind:
                                RefKind::Writable {
                                    row_type: a,
                                    field: x,
                                },
                        },
                        TypeDef::Reference {
                            kind:
                                RefKind::Writable {
                                    row_type: b,
                                    field: y,
                                },
                        },
                    ) = (self.ty(actual)?, self.ty(expected.ty)?)
                    {
                        // A contract states a handle's whole type in the field.
                        let (a, b) = (self.row_field(*a, *x)?, self.row_field(*b, *y)?);
                        require(
                            a.held(&self.plan.types) == b.held(&self.plan.types),
                            InvalidBinding,
                        )?;
                    } else {
                        self.binding_type(actual, expected)?;
                    }
                }
            }
            SubPlanTarget::Plan { hash } => {
                let remote = self.imported(hash)?;
                // LANG-14 materializes starting rows only on entry creation.
                require(
                    sub.mode == SubPlanMode::NewSpace
                        || remote.interface.collection_defaults.is_empty(),
                    InvalidBinding,
                )?;
                for (&id, binding) in bindings {
                    let expected = remote.inputs.get(&id).ok_or(UnknownInput(id))?;
                    self.export_type(self.binding(binding, row, bound)?, remote, expected.ty)?;
                }
            }
        }
        Ok(())
    }

    fn binding(
        &self,
        binding: &Binding,
        row: Option<TypeId>,
        bound: &mut PlanKeys<HandlerId>,
    ) -> Check<TypeId> {
        let ty = match binding {
            Binding::Input { input } => self.input(*input)?.ty,
            Binding::Constant { constant } => self.value_constant(*constant)?,
            Binding::Compute { function } => {
                let (parameters, result) = self.durable_pure(*function)?;
                require(parameters == row.as_slice(), FunctionSignature)?;
                result
            }
            Binding::Column { field } => {
                let field = self.row_field(row.ok_or(InvalidBinding)?, *field)?;
                if field.optional {
                    self.find_type(|ty| *ty == TypeDef::Optional { value: field.ty })?
                } else {
                    field.ty
                }
            }
            Binding::FieldRef {
                row: field,
                field: id,
            } => {
                let field = self.row_field(row.ok_or(InvalidBinding)?, *field)?;
                let RefKind::RowRef { row_type } = self.reference(field.ty)? else {
                    return Err(InvalidReferenceKind);
                };
                require(!field.optional, InvalidBinding)?;
                self.row_field(*row_type, *id)?;
                self.find_type(|ty| matches!(ty, TypeDef::Reference { kind: RefKind::FieldRef { row_type: row, field } | RefKind::Writable { row_type: row, field } }
                    if row == row_type && field == id))?
            }
            Binding::Collection { relation } => {
                let row_type = self.relation(*relation)?.row_type;
                self.find_type(|ty| {
                    *ty == TypeDef::Reference {
                        kind: RefKind::Collection { row_type },
                    }
                })?
            }
            Binding::Query { query, captured } => {
                let query = self.durable_query(*query)?;
                self.charge(query.parameters.len())?;
                let mut matched = 0;
                let mut unbound = Vec::new();
                for parameter in &query.parameters {
                    if let Some(binding) = captured.get(&parameter.id) {
                        require(
                            parameter.source == ParameterSource::Caller
                                && self.binding(binding, row, bound)? == parameter.ty,
                            InvalidBinding,
                        )?;
                        matched += 1;
                    } else if parameter.source == ParameterSource::Caller {
                        unbound.push(parameter.ty);
                    }
                }
                if matched != captured.len() {
                    self.charge_scan(captured.len().saturating_mul(query.parameters.len()))?;
                    for id in captured.keys() {
                        require(
                            query.parameters.iter().any(|parameter| &parameter.id == id),
                            UnknownParameter(*id),
                        )?;
                    }
                }
                self.signature_ref(&unbound, query.output.row_type, false)?
            }
            Binding::Verb { handler, state } => {
                bound.insert(*handler);
                let handler = self.durable_handler(*handler)?;
                require(state.len() == handler.state.len(), InvalidBinding)?;
                for (&parameter, binding) in state {
                    let input = *handler
                        .state
                        .get(&parameter)
                        .ok_or(UnknownParameter(parameter))?;
                    require(
                        self.binding(binding, row, bound)? == self.input(input)?.ty,
                        InvalidBinding,
                    )?;
                }
                self.signature_ref(&[handler.argument_row_type], handler.result, true)?
            }
            Binding::Output { instance, view } => {
                let sub = self.sub_plan(*instance)?;
                match sub.target {
                    SubPlanTarget::Reference { interface } => {
                        let query = self
                            .interface(interface)?
                            .queries
                            .get(&ExportQueryId(view.0))
                            .ok_or(UnknownView(*view))?;
                        self.find_type(|ty| {
                            *ty == TypeDef::Reference {
                                kind: RefKind::Output {
                                    row_type: query.row_type,
                                },
                            }
                        })?
                    }
                    SubPlanTarget::Plan { hash } => {
                        let imported = self.imported(hash)?;
                        let output = imported
                            .interface
                            .outputs
                            .get(view)
                            .ok_or(UnknownView(*view))?;
                        self.imported_output_type(imported, output.row_type)?
                    }
                }
            }
        };
        self.storable(ty)?;
        Ok(ty)
    }

    fn imported_output_type(&self, imported: &ExecutablePlan, remote: TypeId) -> Check<TypeId> {
        self.charge_scan(self.plan.types.len())?;
        for (index, ty) in self.plan.types.iter().enumerate() {
            let TypeDef::Reference {
                kind: RefKind::Output { row_type },
            } = ty
            else {
                continue;
            };
            if self.matches_import(*row_type, imported, remote)? {
                return Ok(TypeId(index as u32));
            }
        }
        Err(InvalidBinding)
    }

    pub(super) fn find_type(&self, has: impl Fn(&TypeDef) -> bool) -> Check<TypeId> {
        self.find_type_by(1, has)
    }

    /// Finds a type with a test that compares up to `entries` entries for each.
    fn find_type_by(&self, entries: usize, has: impl Fn(&TypeDef) -> bool) -> Check<TypeId> {
        self.charge_scan(self.plan.types.len().saturating_mul(entries))?;
        self.plan
            .types
            .iter()
            .position(has)
            .map(|index| TypeId(index as u32))
            .ok_or(InvalidBinding)
    }

    fn signature_ref(&self, params: &[TypeId], result: TypeId, verb: bool) -> Check<TypeId> {
        self.find_type_by(1 + params.len(), |ty| match ty {
            TypeDef::Reference {
                kind: RefKind::Verb { signature },
            } if verb => self
                .signature(*signature)
                .is_ok_and(|shape| shape == (params, result)),
            TypeDef::Reference {
                kind: RefKind::Query { signature },
            } if !verb => self
                .signature(*signature)
                .is_ok_and(|shape| shape == (params, result)),
            _ => false,
        })
    }

    // The renderer owns label observations, badge state and custody publication.
    // A template supplies only the inputs of those operations.
    fn cfc_component(
        &self,
        template: &TemplateDef,
        tag: &[u8],
        props: &PlanTable<Text, Attribute>,
        children: &[TemplateNode],
    ) -> Check {
        let attr = |name: &str| props.get(&Text::from(name));
        let bound = |name: &str| attr(name).is_some_and(|a| a.hole().is_some());
        let constant = |attr: &Attribute| match attr {
            Attribute::Constant { value } => self.plan.constants.get(value.0 as usize),
            _ => None,
        };
        let valid = match tag {
            b"cf-cfc-label" => bound("value") && children.is_empty(),
            b"cf-custody-answer" => {
                ["terms", "policy", "output"].into_iter().all(bound) && children.is_empty()
            }
            b"cf-cfc-authorship" => {
                bound("value")
                    && bound("author")
                    && (attr("requiredTextIntegrity").is_none() || bound("requiredTextIntegrity"))
            }
            b"cf-author" => bound("value") && children.is_empty(),
            b"cf-cfc-render-boundary" => {
                self.public_children(template, children)?;
                matches!(attr("maxConfidentiality").and_then(constant), Some(Constant::Value{value:Literal::Array{elements},..}) if elements.is_empty())
            }
            _ => false,
        };
        require(valid, InvalidTemplate)?;
        for name in props.keys() {
            let key = name.index_key();
            let allowed = matches!(
                (tag, key),
                (
                    _,
                    b"class" | b"id" | b"title" | b"role" | b"aria-label" | b"slot"
                ) | (
                    b"cf-cfc-label",
                    b"value" | b"kind" | b"atom" | b"variant" | b"text" | b"data-cfc-label-surface",
                ) | (b"cf-custody-answer", b"terms" | b"policy" | b"output")
                    | (b"cf-cfc-render-boundary", b"maxConfidentiality" | b"value")
                    | (
                        b"cf-cfc-authorship",
                        b"value"
                            | b"author"
                            | b"avatar"
                            | b"authorName"
                            | b"badgePlacement"
                            | b"data-badge-placement"
                            | b"data-authorship-surface"
                            | b"verifyTextIntegrity"
                            | b"allowLiteralText"
                            | b"requiredTextIntegrity",
                    )
                    | (b"cf-author", b"value")
            );
            require(allowed, InvalidTemplate)?;
        }
        Ok(())
    }

    // Every dynamic descendant of a public boundary needs a public sink.
    // Branches, lists and applications carry additional existence channels.
    fn public_children(&self, template: &TemplateDef, children: &[TemplateNode]) -> Check {
        for node in children {
            match node {
                TemplateNode::Text { .. } => {}
                TemplateNode::Hole { hole } => {
                    let slot = template.holes.get(hole).ok_or(UnknownHole(*hole))?;
                    let SinkClass::Trusted { policy } = slot.sink else {
                        return Err(InvalidTemplate);
                    };
                    require(
                        self.plan
                            .policies
                            .get(&policy)
                            .is_some_and(|p| p.confidentiality.clauses.is_empty()),
                        InvalidTemplate,
                    )?;
                }
                TemplateNode::Fragment { children } => self.public_children(template, children)?,
                TemplateNode::Element {
                    attributes,
                    events,
                    children,
                    ..
                } if events.is_empty()
                    && attributes
                        .values()
                        .all(|a| matches!(a, Attribute::Constant { .. })) =>
                {
                    self.public_children(template, children)?
                }
                _ => return Err(InvalidTemplate),
            }
        }
        Ok(())
    }

    /// Returns the value of a constant attribute. Every attribute that names a
    /// constant reads its text again, so each use is charged for the length.
    fn attribute_constant(&self, id: ConstantId) -> Check<&Literal> {
        let Constant::Value { value, .. } = self.constant(id)? else {
            return Err(InvalidConstant);
        };
        if let Literal::String { value } = value {
            self.charge(scan_work(value.index_key().len()))?;
        }
        Ok(value)
    }

    /// Finds the templates whose nodes are put inside an `svg` of another
    /// template. The browser gives those nodes another namespace, so no template
    /// may be used both inside and outside a drawing.
    fn drawings(&self) -> Check<PlanKeys<TemplateId>> {
        let mut drawings = PlanKeys::new();
        let mut inside = Vec::new();
        // The templates that each template refers to outside its own drawings.
        let mut uses = PlanTable::<TemplateId, Vec<TemplateId>>::new();
        for (&id, template) in &self.plan.templates {
            let mut nodes = vec![(&template.root, false)];
            while let Some((node, drawn)) = nodes.pop() {
                let mut refer = |target| {
                    if drawn {
                        inside.push(target);
                    } else {
                        uses.entry(id).or_default().push(target);
                    }
                };
                match node {
                    TemplateNode::Element { tag, children, .. } => {
                        let drawn = drawn || tag.index_key() == b"svg";
                        nodes.extend(children.iter().map(|child| (child, drawn)));
                    }
                    TemplateNode::Component { children, .. }
                    | TemplateNode::Fragment { children } => {
                        nodes.extend(children.iter().map(|child| (child, drawn)));
                    }
                    TemplateNode::Region { arms, default, .. } => {
                        arms.values().chain(default).copied().for_each(refer);
                    }
                    TemplateNode::List { item, .. } => refer(*item),
                    _ => {}
                }
                self.charge(1)?;
            }
        }
        while let Some(id) = inside.pop() {
            if drawings.insert(id) {
                inside.extend(uses.get(&id).into_iter().flatten());
            }
        }
        for (id, targets) in &uses {
            self.charge_scan(targets.len())?;
            require(
                drawings.contains(id) || !targets.iter().any(|id| drawings.contains(id)),
                InvalidTemplate,
            )?;
        }
        Ok(drawings)
    }

    /// Checks an element of a drawing, apart from its children.
    fn drawing(
        &self,
        scene: &Scene<'_>,
        tag: &Text,
        attributes: &PlanTable<Text, Attribute>,
        attributes_by_hole: &mut PlanTable<HoleId, bool>,
    ) -> Check {
        require(drawing_element(tag), InvalidTemplate)?;
        for (name, attribute) in attributes {
            let valid = match attribute {
                Attribute::Constant { value } => {
                    drawing_attribute(name, self.attribute_constant(*value)?) == Some(true)
                }
                Attribute::Hole { hole: id } => {
                    let hole = scene.template.holes.get(id).ok_or(UnknownHole(*id))?;
                    // The browser checks the value, and leaves out the attribute
                    // if the value is refused. The hole must not write a style.
                    computed_drawing_attribute(name)
                        && hole.sink == SinkClass::Attribute
                        && self.present_kind(hole.ty, kind::DRAWN)?
                        && attributes_by_hole
                            .insert(*id, false)
                            .is_none_or(|style| !style)
                }
                Attribute::Named { .. } => false,
            };
            require(valid, InvalidTemplate)?;
        }
        Ok(())
    }

    fn direct_projection(&self, query: &QueryDef, field: FieldId, row_only: bool) -> Check<bool> {
        let (id, arguments, source_count, item) =
            match &query.nodes[query.output.node.0 as usize].operator {
                Operator::ApplyWithArguments {
                    function,
                    arguments,
                    sources,
                    ..
                } => (*function, arguments, sources.len(), false),
                Operator::Project {
                    function,
                    arguments,
                    sources,
                    ..
                } => (*function, arguments, sources.len(), true),
                _ => return Ok(false),
            };
        let block = &self.function(id)?.body;
        // At most four values are looked up, each with one scan.
        self.charge_scan(block.instructions.len() * 4)?;
        let op = |value: ValueId| {
            block
                .instructions
                .iter()
                .filter(|i| i.result.is_some())
                .nth((value.0 as usize).checked_sub(block.parameters.len())?)
                .map(|i| &i.operation)
        };
        let Exit::Return {
            value: Some(result),
        } = block.exit
        else {
            return Ok(false);
        };
        let result = match op(result) {
            Some(Operation::ArrayNew { elements }) if elements.len() == 1 => elements[0],
            _ => result,
        };
        let Some(Operation::RecordNew { fields }) = op(result) else {
            return Ok(false);
        };
        self.charge_scan(fields.len() + query.parameters.len())?;
        let value = fields
            .iter()
            .find(|v| v.field == field.0)
            .ok_or(InvalidBinding)?
            .value;
        let parameter = |v: ValueId| (v.0 as usize) < block.parameters.len();
        if item && let Some(Operation::RowGet { row, .. }) = op(value) {
            let row = match op(*row) {
                Some(Operation::RowResolve { row, .. }) => *row,
                _ => *row,
            };
            return Ok(parameter(row) && row.0 as usize == block.parameters.len() - 1);
        }
        if row_only {
            return Ok(item && parameter(value) && value.0 as usize == block.parameters.len() - 1);
        }
        let Some(index) = (value.0 as usize).checked_sub(source_count) else {
            return Ok(false);
        };
        Ok(
            matches!(arguments.get(index),Some(QueryArgument::Parameter{id}) if query.parameters.iter().any(|p|p.id==*id && matches!(p.source,ParameterSource::Input{..}))),
        )
    }

    /// A membership act is one display. Every field belongs to that display
    /// alone. A control that contains it discloses every field. A display
    /// outside a control cannot serve as evidence for any control.
    pub(super) fn access_disclosures(
        &self,
        template: &TemplateDef,
        sites: &PlanTable<u32, ReviewedSite<'_>>,
    ) -> Check {
        let mut owners = PlanTable::new();
        let mut pending = vec![(&template.root, None)];
        while let Some((node, enclosing)) = pending.pop() {
            let (events, children) = match node {
                TemplateNode::Component {
                    component,
                    properties,
                    children,
                    events,
                } if component.index_key() == b"cf-access" => {
                    require(children.is_empty() && events.is_empty(), InvalidTemplate)?;
                    let mut names = Vec::new();
                    for (name, property) in properties {
                        let (Attribute::Hole { hole } | Attribute::Named { hole, .. }) = property
                        else {
                            return Err(InvalidTemplate);
                        };
                        let slot = template.holes.get(hole).ok_or(UnknownHole(*hole))?;
                        let ty = self.ty(slot.ty)?;
                        let field = name.index_key();
                        require(
                            matches!(ty, TypeDef::Enum { .. } | TypeDef::Union { .. })
                                == matches!(property, Attribute::Named { .. }),
                            InvalidTemplate,
                        )?;
                        let ty = match ty {
                            TypeDef::Union { cases } => {
                                require(
                                    properties.len() == 7
                                        && !matches!(field, b"accessAct" | b"accessSpace")
                                        && cases.len() == 2
                                        && self.ty(*cases.get(&1).ok_or(InvalidTemplate)?)?
                                            == &TypeDef::Bool,
                                    InvalidTemplate,
                                )?;
                                self.ty(*cases.get(&0).ok_or(InvalidTemplate)?)?
                            }
                            _ => ty,
                        };
                        require(
                            matches!(&slot.sink, SinkClass::ComponentProperty { property } if property == name)
                                && match field {
                                    // Literal text lowers to String. The displayed
                                    // value must be everyone or a principal when
                                    // reconstructing the signed terms.
                                    b"accessSubject" => match ty {
                                        TypeDef::Principal | TypeDef::String => true,
                                        TypeDef::Enum { cases } => {
                                            cases.values().all(|s| s.index_key() == b"everyone")
                                        }
                                        _ => false,
                                    },
                                    b"accessMembers" | b"accessUntil" | b"accessLimit" => {
                                        *ty == TypeDef::Number
                                    }
                                    b"accessAct" | b"accessRole" | b"accessSpace" => {
                                        matches!(ty, TypeDef::String | TypeDef::Enum { .. })
                                    }
                                    _ => false,
                                },
                            InvalidTemplate,
                        )?;
                        names.push(field);
                        require(owners.insert(*hole, enclosing).is_none(), InvalidTemplate)?;
                    }
                    names.sort_unstable();
                    require(
                        matches!(
                            names.as_slice(),
                            [
                                b"accessAct",
                                b"accessRole",
                                b"accessSpace",
                                b"accessSubject"
                            ] | [b"accessAct", b"accessSpace", b"accessSubject"]
                                | [b"accessAct", b"accessMembers", b"accessSpace"]
                                | [
                                    b"accessAct",
                                    b"accessLimit",
                                    b"accessRole",
                                    b"accessSpace",
                                    b"accessUntil"
                                ]
                                | [
                                    b"accessAct",
                                    b"accessLimit",
                                    b"accessMembers",
                                    b"accessRole",
                                    b"accessSpace",
                                    b"accessSubject",
                                    b"accessUntil"
                                ]
                        ),
                        InvalidTemplate,
                    )?;
                    continue;
                }
                TemplateNode::Element {
                    events, children, ..
                }
                | TemplateNode::Component {
                    events, children, ..
                } => (events, children),
                TemplateNode::Fragment { children } => {
                    pending.extend(children.iter().map(|child| (child, enclosing)));
                    continue;
                }
                _ => continue,
            };
            let control = events.values().find_map(|event| match event.target {
                EventBindingTarget::Reviewed { node, .. } => Some(node),
                _ => None,
            });
            pending.extend(children.iter().map(|child| (child, control.or(enclosing))));
        }
        for (&id, site) in sites {
            if let EventBindingTarget::Reviewed { discloses, .. } = &site.event.target {
                for hole in discloses {
                    if let Some(owner) = owners.get(hole) {
                        require(*owner == Some(id), InvalidEventBinding)?;
                    }
                }
            }
        }
        for (hole, owner) in &owners {
            if let Some(id) = owner {
                require(
                    matches!(&sites[id].event.target, EventBindingTarget::Reviewed { discloses, .. } if discloses.contains(hole)),
                    InvalidEventBinding,
                )?;
            }
        }
        Ok(())
    }

    fn template_node(
        &self,
        scene: &Scene<'_>,
        node: &TemplateNode,
        editors: &mut editors::Editors,
        bound: &mut PlanKeys<HandlerId>,
        attributes_by_hole: &mut PlanTable<HoleId, bool>,
        drawing: bool,
    ) -> Check {
        let Scene { template, row, .. } = *scene;
        match node {
            TemplateNode::Element {
                tag,
                attributes,
                children,
                events,
            } if drawing || tag.index_key() == b"svg" => {
                require(events.is_empty(), InvalidTemplate)?;
                self.drawing(scene, tag, attributes, attributes_by_hole)?;
                for child in children {
                    self.template_node(scene, child, editors, bound, attributes_by_hole, true)?;
                }
            }
            TemplateNode::Text { value } if drawing => {
                let blank = value.index_key().iter().all(u8::is_ascii_whitespace);
                require(blank, InvalidTemplate)?;
            }
            TemplateNode::Component { .. }
            | TemplateNode::Hole { .. }
            | TemplateNode::Guest { .. }
            | TemplateNode::Application { .. }
            | TemplateNode::MemberView { .. }
                if drawing =>
            {
                return Err(InvalidTemplate);
            }
            TemplateNode::Element {
                tag,
                attributes,
                children,
                events,
                ..
            }
            | TemplateNode::Component {
                component: tag,
                properties: attributes,
                children,
                events,
                ..
            } => {
                let native = node.uses_native_properties();
                require(allowed_tag(tag, native), InvalidTemplate)?;
                if tag.index_key() == b"cf-space-act" {
                    require(
                        !native
                            && events.is_empty()
                            && children.is_empty()
                            && attributes.contains_key(&Text::from("act"))
                            && attributes.contains_key(&Text::from("verb")),
                        InvalidTemplate,
                    )?;
                }
                if tag.index_key() == b"cf-url-param" {
                    // A link raises this event with no gesture, so its handler
                    // may change nothing outside the session.
                    let mut events = events.iter();
                    let (Some((event, binding)), None) = (events.next(), events.next()) else {
                        return Err(InvalidTemplate);
                    };
                    let name = match attributes.get(&Text::from("name")) {
                        Some(Attribute::Constant { value }) => match self.constant(*value)? {
                            Constant::Value { value, .. } => literal_text(value),
                            _ => None,
                        },
                        _ => None,
                    };
                    require(
                        !native
                            && children.is_empty()
                            && attributes.len() == 2
                            && attributes.contains_key(&Text::from("value"))
                            && name.is_some_and(|name| url_parameter(&name))
                            && event.index_key() == b"cf-change"
                            && binding.prediction == Prediction::SessionLocal,
                        InvalidTemplate,
                    )?;
                }
                if tag.index_key() == b"cf-principal" {
                    let [TemplateNode::Hole { hole }] = children.as_slice() else {
                        return Err(InvalidTemplate);
                    };
                    let slot = template.holes.get(hole).ok_or(UnknownHole(*hole))?;
                    require(
                        slot.sink == SinkClass::Text && self.ty(slot.ty)? == &TypeDef::Principal,
                        InvalidTemplate,
                    )?;
                }
                if matches!(
                    tag.index_key(),
                    b"cf-principal-input" | b"cf-person-input" | b"cf-people"
                ) {
                    require(children.is_empty(), InvalidTemplate)?;
                }
                require(
                    !tag.index_key().eq_ignore_ascii_case(b"cf-iframe"),
                    InvalidTemplate,
                )?;
                // No client draws this element. Stored plans can hold it.
                self.list_attribute(!matches!(
                    tag.index_key(),
                    b"cf-link-preview" | b"cf-cfc-authorship"
                ));
                if tag.index_key() == b"cf-file" {
                    // Progress and object locations belong exclusively to the browser host.
                    for (name, attribute) in attributes {
                        match name.index_key() {
                            b"src" => require(
                                matches!(attribute, Attribute::Hole { hole }
                                    if template.holes.get(hole).is_some_and(|h| h.sink == SinkClass::BlobSource)),
                                InvalidTemplate,
                            )?,
                            b"name" | b"class" | b"id" | b"title" | b"aria-label" | b"role"
                            | b"slot" | b"style" => {}
                            _ => return Err(InvalidTemplate),
                        }
                    }
                }
                let declared = attributes.contains_key(&Text::from("data-ui-action"));
                require(
                    attributes.contains_key(&Text::from("data-ui-pattern"))
                        == attributes.contains_key(&Text::from("data-ui-event-integrity")),
                    InvalidTemplate,
                )?;
                let mut reviewed = false;
                for (name, event) in events {
                    if let EventBindingTarget::Handler { handler }
                    | EventBindingTarget::Reviewed { handler, .. } = event.target
                    {
                        let candidate =
                            declared && self.plan.interface.reviewed_writers.contains(&handler);
                        require(
                            candidate
                                == matches!(event.target, EventBindingTarget::Reviewed { .. })
                                && !(candidate && reviewed),
                            InvalidEventBinding,
                        )?;
                        // A label click can also activate its associated control.
                        // Require the gesture binding on the control itself.
                        if candidate && tag.index_key().eq_ignore_ascii_case(b"label") {
                            require(
                                !name.index_key().eq_ignore_ascii_case(b"click"),
                                InvalidEventBinding,
                            )?;
                        }
                        reviewed |= candidate;
                    }
                    let file_event = name.index_key() == b"cf-files";
                    // A principal reaches a handler from the two controls
                    // where the viewer chose it: the principal input, and
                    // a finder's pick of a profile.
                    let principal_input = tag.index_key() == b"cf-principal-input"
                        || (tag.index_key() == b"cf-person-input"
                            && name.index_key() == b"cf-pick-principal");
                    if principal_input {
                        require(
                            (name.index_key() == b"cf-change"
                                || tag.index_key() == b"cf-person-input")
                                && payloads(event).count() == 1,
                            InvalidEventBinding,
                        )?;
                    }
                    let source = if file_event {
                        EventSource::File
                    } else if principal_input {
                        EventSource::Principal
                    } else {
                        EventSource::Element
                    };
                    self.event_binding(scene, event, row, bound, source)?;
                    if file_event {
                        require(
                            tag.index_key() == b"cf-file"
                                && event.prediction == Prediction::ConfirmedOnly
                                && payloads(event)
                                    .map(|(_, name)| name.index_key())
                                    .eq([b"files"]),
                            InvalidEventBinding,
                        )?;
                    }
                    if name.index_key() == b"cf-selection-change" {
                        require(
                            tag.index_key() == b"cf-code-editor"
                                && matches!(node, TemplateNode::Component { .. })
                                && self.selection_data(event)?,
                            InvalidEventBinding,
                        )?;
                    }
                }
                let editor = self.editor(node);
                let cfc = [
                    b"cf-cfc-label".as_slice(),
                    b"cf-author",
                    b"cf-cfc-authorship",
                    b"cf-cfc-render-boundary",
                    b"cf-custody-answer",
                ]
                .iter()
                .any(|name| tag.index_key().eq_ignore_ascii_case(name));
                if cfc {
                    require(
                        matches!(node, TemplateNode::Component { .. }) && events.is_empty(),
                        InvalidTemplate,
                    )?;
                    self.cfc_component(template, tag.index_key(), attributes, children)?;
                }
                let properties_only = cfc
                    || [
                        b"cf-empty-state".as_slice(),
                        b"cf-link-preview",
                        b"cf-message-input",
                        b"cf-image-input",
                    ]
                    .iter()
                    .any(|component| tag.index_key().eq_ignore_ascii_case(component));
                for (name, attribute) in attributes {
                    if name
                        .index_key()
                        .get(..b"data-ui-".len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data-ui-"))
                    {
                        require(
                            matches!(
                                name.index_key(),
                                b"data-ui-pattern" | b"data-ui-event-integrity" | b"data-ui-action"
                            ),
                            InvalidTemplate,
                        )?;
                        let Attribute::Constant { value } = attribute else {
                            return Err(InvalidTemplate);
                        };
                        let text = literal_text(self.attribute_constant(*value)?);
                        require(
                            text.is_some_and(|text| !text.trim().is_empty()),
                            InvalidTemplate,
                        )?;
                    }
                    match attribute {
                        Attribute::Constant { value } => {
                            let value = self.attribute_constant(*value)?;
                            require(constant_sink(tag, name, value, native), InvalidTemplate)?;
                            self.list_attribute(listed_attribute(tag, name, None, native));
                        }
                        Attribute::Hole { hole } | Attribute::Named { hole, .. } => {
                            let id = *hole;
                            let hole = template.holes.get(&id).ok_or(UnknownHole(id))?;
                            // A hole has one value at every destination. A byline
                            // replaces its value with the author, so it cannot
                            // also supply a control that shows the value itself.
                            if tag.index_key() == b"cf-author" && name.index_key() == b"value" {
                                require(!scene.shown.contains(&id), InvalidTemplate)?;
                            }
                            if let Attribute::Named { shape, .. } = attribute {
                                require(
                                    !native
                                        && matches!(hole.sink, SinkClass::ComponentProperty { .. }),
                                    InvalidTemplate,
                                )?;
                                self.value_shape(shape, self.ty(hole.ty)?, 0, false)?;
                            }
                            // These components receive every value as a property. An
                            // attribute hole would skip the property's own check.
                            if properties_only && !name.index_key().eq_ignore_ascii_case(b"style") {
                                require(
                                    !native
                                        && matches!(&hole.sink, SinkClass::ComponentProperty { property } if property == name),
                                    InvalidTemplate,
                                )?;
                            }
                            // A generic attribute may encode a style declaration.
                            // Its registration must have one unambiguous writer.
                            if hole.sink == SinkClass::Attribute {
                                let style = name.index_key().eq_ignore_ascii_case(b"style");
                                require(
                                    attributes_by_hole
                                        .insert(id, style)
                                        .is_none_or(|prior| prior == style),
                                    InvalidTemplate,
                                )?;
                                if style {
                                    let mut ty = hole.ty;
                                    while let TypeDef::Optional { value } = self.ty(ty)? {
                                        ty = *value;
                                    }
                                    require(
                                        matches!(
                                            self.ty(ty)?,
                                            TypeDef::String | TypeDef::Enum { .. }
                                        ),
                                        InvalidTemplate,
                                    )?;
                                    continue;
                                }
                            }
                            require(
                                attribute_sink(tag, name, &hole.sink, native),
                                InvalidTemplate,
                            )?;
                            self.list_attribute(listed_attribute(
                                tag,
                                name,
                                Some(&hole.sink),
                                native,
                            ));
                            if matches!(&hole.sink, SinkClass::ComponentProperty { property } if property.index_key() == b"value")
                            {
                                let mut ty = hole.ty;
                                while let TypeDef::Optional { value } = self.ty(ty)? {
                                    ty = *value;
                                }
                                editors.record(
                                    (scene.id, id),
                                    editor.filter(|_| {
                                        self.plan.types[ty.0 as usize] == TypeDef::String
                                    }),
                                );
                            }
                            if native && matches!(hole.sink, SinkClass::ComponentProperty { .. }) {
                                require(self.native_property_type(hole.ty)?, InvalidTemplate)?;
                            }
                        }
                    }
                }
                if tag.index_key() == b"cf-principal" {
                    return Ok(());
                }
                for child in children {
                    self.template_node(scene, child, editors, bound, attributes_by_hole, false)?;
                }
            }
            TemplateNode::Fragment { children } => {
                for child in children {
                    self.template_node(scene, child, editors, bound, attributes_by_hole, drawing)?;
                }
            }
            TemplateNode::Text { .. } => {}
            TemplateNode::Hole { hole } => {
                let hole = template.holes.get(hole).ok_or(UnknownHole(*hole))?;
                require(
                    !matches!(self.ty(hole.ty)?, TypeDef::Principal | TypeDef::Opaque)
                        && matches!(hole.sink, SinkClass::Text | SinkClass::Trusted { .. }),
                    InvalidTemplate,
                )?;
            }
            TemplateNode::Guest { frame, events } => {
                self.guest(scene, row, frame, events, bound)?
            }
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let hole = template.holes.get(selector).ok_or(UnknownHole(*selector))?;
                check_cases(
                    self.ty(hole.ty)?,
                    arms.keys(),
                    default.is_some(),
                    CaseContext::Region,
                )?;
                for &id in arms.values().chain(default) {
                    self.template(id)?;
                }
            }
            TemplateNode::List {
                view,
                window,
                item,
                key,
            } => {
                let view = self.view(*view)?;
                require(
                    self.view(self.template(*item)?.view)?.row_type == view.row_type,
                    InvalidTemplate,
                )?;
                let check = QueryCheck {
                    schema: self,
                    query: self.query(view.query)?,
                };
                check.window(view.row_type, window)?;
                self.charge_scan(check.query.nodes.len())?;
                check.identity(key)?;
                require(*key != ElementIdentity::Untraced, QueryIdentity)?;
            }
            TemplateNode::Application { sub_plan, bindings } => {
                let sub = self.sub_plan(*sub_plan)?;
                require(sub.mode != SubPlanMode::NewSpace, InvalidBinding)?;
                if let SubPlanTarget::Reference { interface } = sub.target {
                    if !self.plan.interface.ref_sites.contains_key(sub_plan) {
                        let SubPlanMode::PerRow { query } = sub.mode else {
                            return Err(InvalidReferenceOrigin);
                        };
                        let nodes = self.plan.queries.values().map(|q| q.nodes.len());
                        self.charge_scan(nodes.fold(0, usize::saturating_add))?;
                        let applied = self.plan.queries.values().flat_map(|q| &q.nodes).any(|node| {
                            matches!(node.operator,Operator::PerRowRef{sub_plan:id,..} if id==*sub_plan)
                        });
                        require(
                            query == self.view(template.view)?.query && applied,
                            InvalidReferenceOrigin,
                        )?;
                        return self.sub_bindings(sub, bindings, Some(row), bound);
                    }
                    let Some(Binding::Column { field }) =
                        self.plan.interface.ref_sites.get(sub_plan)
                    else {
                        return Err(InvalidReferenceOrigin);
                    };
                    let ty = self.row_field(row, *field)?.ty;
                    let ty = match self.ty(ty)? {
                        TypeDef::Optional { value } => *value,
                        _ => ty,
                    };
                    let query_id = self.view(template.view)?.query;
                    let query = self.query(query_id)?;
                    require(
                        matches!(self.reference(ty)?, RefKind::PatternRef {interface:i} if *i==interface)
                            && self.direct_projection(query, *field, false)?
                            && match sub.mode {
                                SubPlanMode::Once => !matches!(
                                    query.nodes[query.output.node.0 as usize].operator,
                                    Operator::Project { .. }
                                ),
                                SubPlanMode::NewSpace => false,
                                SubPlanMode::PerRow { query } => query == query_id,
                            },
                        InvalidReferenceOrigin,
                    )?;
                    let inputs = &self.interface(interface)?.inputs;
                    self.charge_scan(inputs.len())?;
                    require(
                        inputs.iter().all(|(id, input)| {
                            input.ty.optional || bindings.contains_key(&InputId(id.0))
                        }),
                        InvalidBinding,
                    )?;
                }
                self.sub_bindings(sub, bindings, Some(row), bound)?
            }
            TemplateNode::MemberView {
                member,
                interface,
                view,
            } => {
                let member = template.holes.get(member).ok_or(UnknownHole(*member))?;
                require(
                    matches!(self.reference(member.ty)?, RefKind::Instance { interface: id } if id == interface),
                    InvalidReferenceKind,
                )?;
                self.interface(*interface)?
                    .queries
                    .get(&ExportQueryId(view.0))
                    .ok_or(UnknownView(*view))?;
            }
        }
        Ok(())
    }

    /// Checks whether every value of the hole type decodes to a browser scalar.
    fn native_property_type(&self, id: TypeId) -> Check<bool> {
        self.present_kind(id, kind::NATIVE)
    }

    /// Whether the type, apart from absence, is in one of the families.
    fn present_kind(&self, mut id: TypeId, mask: u16) -> Check<bool> {
        loop {
            match self.ty(id)? {
                TypeDef::Optional { value } | TypeDef::Available { value } => id = *value,
                ty => return Ok(kind::accepts(ty, mask)),
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn event_binding(
        &self,
        scene: &Scene<'_>,
        event: &EventBinding,
        row: TypeId,
        bound: &mut PlanKeys<HandlerId>,
        source: EventSource,
    ) -> Check {
        let template = scene.template;
        let argument = self.row(event.argument_row_type)?;
        let handler = match &event.target {
            EventBindingTarget::Handler { handler }
            | EventBindingTarget::Reviewed { handler, .. } => {
                if source == EventSource::Guest {
                    require(
                        !self.plan.interface.trusted_actions.contains_key(handler)
                            && !self.plan.interface.reviewed_writers.contains(handler)
                            && self.gestures(*handler).is_empty(),
                        InvalidEventBinding,
                    )?;
                }
                // RULING-PENDING(LANG-122) Check the arguments independently of the compiler.
                if let EventBindingTarget::Reviewed {
                    node, discloses, ..
                } = &event.target
                {
                    let site = scene
                        .sites
                        .get(node)
                        .filter(|site| std::ptr::eq(event, site.event))
                        .ok_or(InvalidEventBinding)?;
                    let constants = &self.plan.constants;
                    require(
                        self.plan.interface.reviewed_writers.contains(handler)
                            && event.prediction == Prediction::ConfirmedOnly
                            && match site.contract(constants) {
                                Some(contract) => self.admits_action(*handler, &contract)?,
                                None => false,
                            },
                        InvalidEventBinding,
                    )?;
                    let mut columns = PlanKeys::new();
                    for hole in discloses {
                        let def = template.holes.get(hole).ok_or(UnknownHole(*hole))?;
                        require(scene.shown.contains(hole), InvalidEventBinding)?;
                        columns.insert(def.field);
                    }
                    for argument in event.arguments.values() {
                        require(
                            match argument {
                                EventArgument::Payload { .. } | EventArgument::Constant { .. } => {
                                    true
                                }
                                EventArgument::Column { field } => {
                                    columns.contains(field)
                                        || self.direct_projection(
                                            self.query(self.view(template.view)?.query)?,
                                            *field,
                                            true,
                                        )?
                                }
                                EventArgument::Compute { function } => self
                                    .plan
                                    .captured_principal(*function)
                                    .is_some_and(|field| columns.contains(&field)),
                                _ => false,
                            },
                            UndisclosedArgument(scene.id, *node),
                        )?;
                    }
                }
                bound.insert(*handler);
                require(
                    self.handler(*handler)?.argument_row_type == event.argument_row_type,
                    InvalidEventBinding,
                )?;
                Some(*handler)
            }
            EventBindingTarget::VerbRef { reference } => {
                let RefKind::Verb { signature } =
                    self.reference(self.binding(reference, Some(row), bound)?)?
                else {
                    return Err(InvalidReferenceKind);
                };
                require(
                    self.signature(*signature)?.0 == [event.argument_row_type],
                    InvalidEventBinding,
                )?;
                match reference {
                    Binding::Verb { handler, .. } => Some(*handler),
                    _ => None,
                }
            }
            EventBindingTarget::FieldRef { reference } => {
                let RefKind::Writable { row_type, field } =
                    self.reference(self.binding(reference, Some(row), bound)?)?
                else {
                    return Err(InvalidReferenceKind);
                };
                require(
                    argument.len() == 1
                        && argument.values().next() == Some(self.row_field(*row_type, *field)?),
                    InvalidEventBinding,
                )?;
                None
            }
        };
        for (&field, binding) in &event.arguments {
            let expected = self.row_field(event.argument_row_type, field)?;
            let payload = matches!(binding, EventArgument::Payload { .. });
            if source == EventSource::File && payload {
                require(
                    !expected.optional
                        && expected.requires_integrity.is_none()
                        && self.file_list(expected.ty)?,
                    InvalidEventBinding,
                )?;
            } else if source == EventSource::Guest
                && matches!(binding, EventArgument::GuestRow { .. })
            {
                require(
                    !expected.optional && expected.requires_integrity.is_none(),
                    InvalidEventBinding,
                )?;
            } else if source == EventSource::Guest
                && matches!(self.ty(expected.ty)?, TypeDef::Principal | TypeDef::Bytes)
            {
                require(
                    matches!(binding,EventArgument::Payload{name} if !name.index_key().is_empty())
                        && !expected.optional
                        && expected.requires_integrity.is_none(),
                    InvalidEventBinding,
                )?;
            } else if source == EventSource::Principal && payload {
                require(
                    matches!(binding, EventArgument::Payload { name } if name.index_key() == b"value")
                        && !expected.optional
                        && expected.requires_integrity.is_none()
                        && matches!(self.ty(expected.ty)?, TypeDef::Principal),
                    InvalidEventBinding,
                )?;
            } else {
                self.event_argument(binding, row, expected)?;
            }
        }
        self.charge_scan(argument.len())?;
        require(
            argument
                .iter()
                .all(|(field, ty)| ty.optional || event.arguments.contains_key(field)),
            InvalidEventBinding,
        )?;

        let mut lookups = PlanKeys::new();
        for lookup_entry in &event.lookups {
            let query = self.query(lookup_entry.query)?;
            self.charge_scan(query.parameters.len())?;
            lookups.insert(lookup_entry.query);
            let mut count = 0;
            for p in query
                .parameters
                .iter()
                .filter(|p| p.source == ParameterSource::Caller)
            {
                let binding = lookup_entry
                    .parameters
                    .get(&p.id)
                    .ok_or(UnknownParameter(p.id))?;
                let expected = FieldType {
                    ty: p.ty,
                    optional: false,
                    requires_integrity: None,
                };
                self.event_argument(binding, row, &expected)?;
                count += 1;
            }
            require(lookup_entry.parameters.len() == count, InvalidEventBinding)?;
        }
        for field in &event.session_reads {
            self.field_use(field)?;
            require(
                self.relation(field.relation)?.scope == Scope::PerSession,
                EventSessionReads,
            )?;
        }
        if let Some(id) = handler {
            let handler = self.handler(id)?;
            let effects = &self.function(handler.function)?.effects;
            require(lookups == effects.reads.queries, EventLookups)?;
            if event.prediction != Prediction::SessionLocal {
                for &id in &handler.effects.reads.queries {
                    require(!self.reads_room(id)?, EventPrediction)?;
                }
            }
            require(
                *self.session_reads(id)? == event.session_reads,
                EventSessionReads,
            )?;
            require(
                event.prediction == Prediction::ConfirmedOnly
                    || !effects.context.contains(&ContextValue::SessionKey),
                EventPrediction,
            )?;
            match &event.prediction {
                Prediction::ConfirmedOnly => {}
                Prediction::Predict { holes } => {
                    for &hole in holes {
                        template.holes.get(&hole).ok_or(UnknownHole(hole))?;
                    }
                    require(
                        source != EventSource::File
                            && crate::predictable(self.plan, id, |n| self.charge(n).is_ok()),
                        EventPrediction,
                    )?;
                }
                Prediction::SessionLocal => {
                    require(
                        matches!(event.target, EventBindingTarget::Handler { .. }),
                        EventPrediction,
                    )?;
                    self.session_local(id)?;
                }
            }
        } else {
            require(lookups.is_empty(), EventLookups)?;
            require(event.session_reads.is_empty(), EventSessionReads)?;
            require(
                event.prediction == Prediction::ConfirmedOnly,
                EventPrediction,
            )?;
        }
        Ok(())
    }

    /// Checks that a handler can run in one session without a server.
    pub(super) fn local_handler(&self, id: HandlerId) -> Check {
        let handler = self.handler(id)?;
        let function = self.function(handler.function)?;
        let effects = &function.effects;
        // A local lookup can consume only room snapshots. A declared
        // input alone cannot prove that all the operators are local.
        for &id in &effects.reads.queries {
            let query = self.query(id)?;
            self.charge(query.nodes.len() + query.inputs.len())?;
            let mut rooms = PlanKeys::new();
            for node in &query.nodes {
                let Operator::Present { field } = &node.operator else {
                    return Err(EventPrediction);
                };
                rooms.insert(ViewInput::Relation {
                    relation: field.relation,
                });
            }
            require(
                !rooms.is_empty() && rooms == query.inputs && query.parameters.is_empty(),
                EventPrediction,
            )?;
        }
        let captured: PlanKeys<_> = effects
            .reads
            .through_parameters
            .keys()
            .filter_map(|param| handler.state.get(param).copied())
            .collect();
        let mut fields: Vec<_> = self.row(handler.argument_row_type)?.values().collect();
        let mut seen = PlanKeys::new();
        while let Some(field) = fields.pop() {
            self.charge(1)?;
            require(field.requires_integrity.is_none(), EventPrediction)?;
            if seen.insert(field.ty)
                && let TypeDef::Record { fields: nested } = self.ty(field.ty)?
            {
                self.charge(nested.len())?;
                fields.extend(nested.values());
            }
        }
        require(
            !effects.context.contains(&ContextValue::Time)
                && !effects.context.contains(&ContextValue::Random)
                && effects
                    .reads
                    .inputs
                    .iter()
                    .all(|input| captured.contains(input))
                && !self.plan.interface.trusted_actions.contains_key(&id)
                && !self.plan.interface.event_floors.contains_key(&id)
                && !self.plan.interface.member_requirements.contains_key(&id)
                && handler.state.values().all(|input| {
                    self.plan
                        .inputs
                        .get(input)
                        .is_some_and(|def| def.wish.is_none() && def.requires_integrity.is_none())
                })
                && handler.exported_verb.is_none_or(|verb| {
                    self.plan
                        .interface
                        .verbs
                        .get(&verb)
                        .is_some_and(|v| v.caller_requirements.is_none())
                }),
            EventPrediction,
        )?;
        let mut relations = Vec::new();
        for used in [&effects.reads.relations, &effects.creates, &effects.removes] {
            relations.extend(used);
        }
        for field in effects.reads.fields.iter().chain(&effects.writes) {
            relations.push(field.relation);
        }
        for &parameter in effects
            .writes_through_parameters
            .keys()
            .chain(effects.reads.through_parameters.keys())
        {
            let RefKind::Writable { row_type, .. } =
                self.reference(parameter_type(&function.body.parameters, parameter)?)?
            else {
                return Err(EventPrediction);
            };
            let targets = self.relations_for(*row_type)?;
            require(!targets.is_empty(), EventPrediction)?;
            relations.extend(targets);
        }
        require(
            effects.effects.is_empty()
                && effects.sends.is_empty()
                && effects.creates_instances.is_empty(),
            EventPrediction,
        )?;
        // Handlers can share one function, and with it these effects.
        self.charge(relations.len())?;
        let relations: PlanKeys<_> = relations.into_iter().collect();
        for id in relations {
            let relation = self.relation(id)?;
            self.charge(1 + relation.fields.len())?;
            require(
                relation.session_local_with(|id| {
                    self.policy(id).is_ok_and(|policy| policy.session_local)
                }),
                EventPrediction,
            )?;
        }
        Ok(())
    }

    // File records are in declaration-independent field order (file, name).
    fn file_list(&self, ty: TypeId) -> Check<bool> {
        let TypeDef::Array { element } = self.ty(ty)? else {
            return Ok(false);
        };
        let TypeDef::Record { fields } = self.ty(*element)? else {
            return Ok(false);
        };
        let (Some(file), Some(name)) = (fields.get(&0), fields.get(&1)) else {
            return Ok(false);
        };
        Ok(fields.len() == 2
            && !file.optional
            && !name.optional
            && file.requires_integrity.is_none()
            && name.requires_integrity.is_none()
            && self.ty(file.ty)? == &TypeDef::Blob
            && self.ty(name.ty)? == &TypeDef::String)
    }

    fn payload_safe(&self, ty: TypeId) -> Check<bool> {
        self.charge(1)?;
        match self.ty(ty)? {
            TypeDef::String | TypeDef::Bool | TypeDef::Number | TypeDef::Int => Ok(true),
            TypeDef::Record { fields } => {
                for field in fields.values() {
                    if field.requires_integrity.is_some() || !self.payload_safe(field.ty)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether an event takes a selection as the editor sends it: the whole
    /// record, or some of its fields, each in a field of the argument.
    fn selection_data(&self, event: &EventBinding) -> Check<bool> {
        let types = [
            TypeDef::Number,
            TypeDef::Bool,
            TypeDef::Number,
            TypeDef::Number,
        ];
        let sent: Vec<_> = SELECTION.into_iter().zip(types).collect();
        let mut taken = 0;
        for (field, name) in payloads(event) {
            taken += 1;
            let field = self.row_field(event.argument_row_type, field)?;
            if name.index_key() == b"detail" {
                let TypeDef::Record { fields } = self.ty(field.ty)? else {
                    return Ok(false);
                };
                let columns = fields.keys().copied().eq(0..sent.len() as u32);
                if field.optional || !columns || event.arguments.len() != 1 {
                    return Ok(false);
                }
                for (field, (_, ty)) in fields.values().zip(&sent) {
                    if field.optional || self.ty(field.ty)? != ty {
                        return Ok(false);
                    }
                }
                continue;
            }
            let Some((_, ty)) = sent
                .iter()
                .find(|(sent, _)| name.index_key() == sent.as_bytes())
            else {
                return Ok(false);
            };
            if self.ty(field.ty)? != ty {
                return Ok(false);
            }
        }
        Ok(taken > 0)
    }

    fn event_argument(&self, binding: &EventArgument, row: TypeId, expected: &FieldType) -> Check {
        let actual = match binding {
            EventArgument::Column { field } => {
                let field = self.row_field(row, *field)?;
                require(!field.optional || expected.optional, InvalidEventBinding)?;
                field.ty
            }
            EventArgument::Compute { function } => {
                let (params, result) = self.pure(*function)?;
                require(params == [row], FunctionSignature)?;
                result
            }
            EventArgument::Constant { value } => self.value_constant(*value)?,
            EventArgument::GuestRow { .. } => return Err(InvalidEventBinding),
            EventArgument::Handle { name } => {
                let reference = match self.ty(expected.ty)? {
                    TypeDef::Reference { .. } => true,
                    // A handler can take a dropped row in the event's `detail`.
                    TypeDef::Record { fields } if fields.len() == 1 => {
                        let field = fields.values().next().expect("one field");
                        matches!(
                            self.ty(field.ty)?,
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        )
                    }
                    _ => false,
                };
                require(
                    !name.index_key().is_empty() && reference,
                    InvalidReferenceOrigin,
                )?;
                expected.ty
            }
            EventArgument::Payload { name } => {
                require(
                    !name.index_key().is_empty()
                        && self.payload_safe(expected.ty)?
                        && expected.requires_integrity.is_none(),
                    InvalidEventBinding,
                )?;
                expected.ty
            }
        };
        self.storable(actual)?;
        self.binding_type(actual, expected)
            .map_err(|_| InvalidEventBinding)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn policies_and_labels(&self) -> Check {
        let interface = &self.plan.interface;
        let mut owned = PlanKeys::new();
        let mut symbols = PlanKeys::new();
        for (digest, policy) in &interface.module_policies {
            require(
                policy.digest() == Some(*digest)
                    && symbols.insert((policy.module, policy.symbol.clone())),
                InvalidPolicy,
            )?;
            for rule in &policy.rules {
                require(
                    owned.insert((policy.module, rule.name.clone())),
                    InvalidPolicy,
                )?;
            }
        }
        let named = interface.module_policies.values().flat_map(|policy| {
            policy
                .transformations()
                .map(|symbol| (&policy.module, symbol))
        });
        let named: PlanKeys<_> = named.collect();
        for (&id, op) in &interface.transformations {
            self.charge_scan(op.symbol.index_key().len())?;
            require(
                named.contains(&(&op.module, &op.symbol))
                    && transformation_binding(self.plan, id, &op.module, &op.symbol)
                        == Ok(op.binding),
                InvalidPolicy,
            )?;
        }
        let mut template_sizes = PlanTable::new();
        for (&id, template) in &self.plan.templates {
            template_sizes.insert(id, (template, node_count(&template.root)));
        }
        for policy in self.plan.policies.values() {
            self.confidentiality(&policy.confidentiality)?;
            self.integrity(&policy.integrity)?;
            let roles = [
                (
                    &policy.authorship,
                    &[atom_kind::AUTHORED_BY, atom_kind::AUTHORED_FOR][..],
                ),
                (
                    &policy.represented_principal,
                    &[atom_kind::REPRESENTS_PRINCIPAL],
                ),
            ];
            for (atom, kinds) in roles {
                require(
                    atom.as_ref().is_none_or(|atom| kinds.contains(&atom.kind)),
                    InvalidPolicy,
                )?;
            }
            for (atom, _) in roles {
                if let Some(atom) = atom {
                    self.atom(atom)?;
                }
            }
            if let Some(writers) = &policy.authorized_writers {
                let mut seen = PlanKeys::new();
                for clause in &writers.clauses {
                    for atom in &clause.alternatives {
                        let valid = match atom.kind {
                            atom_kind::OWNER_PRINCIPAL => match atom.parameters.as_slice() {
                                [
                                    AtomParameter::Context {
                                        value: ContextValue::Principal,
                                    },
                                ] => true,
                                [AtomParameter::Principal { value }] => {
                                    !value.index_key().is_empty()
                                }
                                _ => false,
                            },
                            atom_kind::UI_ACTION => {
                                atom.ui_contract().is_some()
                                    && atom
                                        .paired_handler()
                                        .is_none_or(|id| policy.sole_handler() == Some(id))
                            }
                            atom_kind::ADD_INTEGRITY => {
                                matches!(atom.parameters.as_slice(), [p] if p.certifications().is_some())
                            }
                            _ => {
                                self.atom(atom)?;
                                continue;
                            }
                        };
                        require(
                            valid
                                && clause.alternatives.len() == 1
                                && seen.insert(atom.kind)
                                && atom.guards.is_empty()
                                && atom.evidence.is_empty(),
                            InvalidPolicy,
                        )?;
                    }
                }
            }
        }
        for rule in self.plan.rules.values() {
            if let RulePrincipal::Declared { principal } = &rule.principal {
                self.atom(principal)?;
            }
        }
        for function in &self.plan.functions {
            self.label(
                &function.result_label,
                LabelParameters::Positional(function.body.parameters.len()),
            )?;
        }
        for effect in self.plan.effects.values() {
            let (params, _) = self.function_signature(effect.request)?;
            self.label(
                &effect.request_label,
                LabelParameters::Positional(params.len()),
            )?;
        }
        for (&id, view) in &self.plan.views {
            let query = self.query(view.query)?;
            let valid = LabelParameters::Query(&query.parameters);
            self.label(&view.label, valid)?;
            if let Some(out) = self.plan.interface.outputs.get(&id) {
                self.label(&out.label, valid)?;
            }
        }
        for (target, expr) in &self.plan.labels {
            let parameters = match target {
                LabelTarget::OperatorColumn { query, node, .. }
                | LabelTarget::ElementOrder { query, node }
                | LabelTarget::ElementExistence { query, node } => {
                    let query = self.query(*query)?;
                    let node = query.nodes.get(node.0 as usize).ok_or(InvalidLabelTarget)?;
                    if let LabelTarget::OperatorColumn { field, .. } = target {
                        self.row_field(node.row_type, *field)?;
                    }
                    LabelParameters::Query(&query.parameters)
                }
                LabelTarget::TemplateExistence { template, node } => {
                    let (template, size) =
                        lookup(&template_sizes, *template, UnknownTemplate(*template))?;
                    require((*node as usize) < *size, InvalidLabelTarget)?;
                    let query = self.query(self.view(template.view)?.query)?;
                    LabelParameters::Query(&query.parameters)
                }
                LabelTarget::EffectRequest { effect } => {
                    let (params, _) = self.function_signature(self.effect(*effect)?.request)?;
                    LabelParameters::Positional(params.len())
                }
                LabelTarget::FunctionResult { function } => {
                    let (params, _) = self.function_signature(*function)?;
                    LabelParameters::Positional(params.len())
                }
                LabelTarget::SinkValue { site }
                | LabelTarget::SinkDestination { site }
                | LabelTarget::SinkBranch { site } => {
                    let function = self.function(site.function)?;
                    let op = instruction_site(&function.body, site)?;
                    require(
                        matches!(
                            op,
                            Operation::RowCreate { .. }
                                | Operation::RowSet { .. }
                                | Operation::RowMoveAfter { .. }
                                | Operation::RowRemove { .. }
                                | Operation::FieldSet { .. }
                                | Operation::CollectionAppend { .. }
                                | Operation::CollectionInsert { .. }
                                | Operation::CollectionMove { .. }
                                | Operation::CollectionRemove { .. }
                                | Operation::InstanceCreate { .. }
                                | Operation::InstanceCreateRef { .. }
                                | Operation::Send { .. }
                                | Operation::Space { .. }
                                | Operation::SendMember { .. }
                                | Operation::SendVerb { .. }
                                | Operation::Enqueue { .. }
                        ),
                        InvalidLabelTarget,
                    )?;
                    LabelParameters::Positional(function.body.parameters.len())
                }
            };
            self.label(expr, parameters)?;
        }
        Ok(())
    }

    fn confidentiality(&self, value: &Confidentiality) -> Check {
        for clause in &value.clauses {
            for atom in &clause.alternatives {
                require(crate::reader_parameters(atom), InvalidPolicy)?;
                if atom.kind == atom_kind::CAVEAT {
                    require(clause.alternatives.len() == 1, InvalidPolicy)?;
                    continue;
                }
                if let Some((module, symbol, digest)) = atom.module_reference() {
                    require(
                        self.plan
                            .interface
                            .module_policies
                            .get(digest)
                            .is_some_and(|p| &p.module == module && &p.symbol == symbol),
                        InvalidPolicy,
                    )?;
                    continue;
                }
                self.atom(atom)?;
            }
        }
        Ok(())
    }

    fn integrity(&self, value: &IntegrityExpr) -> Check {
        match value {
            IntegrityExpr::None => Ok(()),
            IntegrityExpr::Atom { atom } => self.atom(atom),
            IntegrityExpr::All { terms } | IntegrityExpr::Any { terms } => {
                require(!terms.is_empty(), InvalidPolicy)?;
                for term in terms {
                    self.integrity(term)?;
                }
                Ok(())
            }
        }
    }

    fn atom(&self, atom: &PolicyAtom) -> Check {
        require(
            matches!(
                atom.kind,
                atom_kind::USER
                    | atom_kind::SERVICE
                    | atom_kind::DISPLAYABLE_TO_USER
                    | atom_kind::EXPIRES
                    | atom_kind::TTL
                    | atom_kind::HANDLER
                    | atom_kind::REVIEWED_HANDLER
                    | atom_kind::AUTHORED_BY
                    | atom_kind::AUTHORED_FOR
                    | atom_kind::REPRESENTS_PRINCIPAL
                    | atom_kind::POLICY_CERTIFIED
            ),
            InvalidPolicy,
        )?;
        if atom.kind == atom_kind::USER
            && atom
                .parameters
                .iter()
                .any(|p| matches!(p, AtomParameter::Input { .. }))
        {
            let [AtomParameter::Input { input }] = atom.parameters.as_slice() else {
                return Err(InvalidPolicy);
            };
            require(
                atom.guards.is_empty() && atom.evidence.is_empty(),
                InvalidPolicy,
            )?;
            let def = self.input(*input)?;
            require(
                matches!(def.kind, InputKind::Value)
                    && def.wish.is_none()
                    && match self.ty(def.ty)? {
                        TypeDef::Principal => true,
                        TypeDef::Array { element } => {
                            matches!(self.ty(*element)?, TypeDef::Principal)
                        }
                        _ => false,
                    },
                InvalidPolicy,
            )?;
        }
        if atom.kind == atom_kind::POLICY_CERTIFIED {
            require(
                atom.guards.is_empty()
                    && atom.evidence.is_empty()
                    && matches!(atom.parameters.as_slice(), [p] if p.nonempty_text().is_some()),
                InvalidPolicy,
            )?;
        }
        if matches!(atom.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER) {
            let handler = self.writer_id(atom).ok_or(InvalidPolicy)?;
            require(self.plan.handlers.contains_key(&handler), InvalidPolicy)?;
        }
        if matches!(
            atom.kind,
            atom_kind::AUTHORED_BY | atom_kind::AUTHORED_FOR | atom_kind::REPRESENTS_PRINCIPAL
        ) {
            require(
                atom.evidence.is_empty()
                    && atom.guards.is_empty()
                    && matches!(
                        atom.parameters.as_slice(),
                        [AtomParameter::Principal { .. }
                            | AtomParameter::Context {
                                value: ContextValue::Principal
                            }]
                    ),
                InvalidPolicy,
            )?;
        }
        for parameter in atom.parameters.iter().chain(atom.guards.values()).chain(
            atom.evidence
                .values()
                .flat_map(|entry| entry.bindings.values()),
        ) {
            self.atom_parameter(parameter)?;
        }
        Ok(())
    }

    fn atom_parameter(&self, parameter: &AtomParameter) -> Check {
        match parameter {
            AtomParameter::Field { field } => {
                self.field_use(field)?;
            }
            AtomParameter::Input { input } => {
                self.input(*input)?;
            }
            AtomParameter::Policy { policy } => {
                self.policy(*policy)?;
            }
            AtomParameter::Tuple { values } => {
                for value in values {
                    self.atom_parameter(value)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn label(&self, label: &LabelExpr, parameters: LabelParameters<'_>) -> Check {
        match label {
            LabelExpr::Declared { policy } => {
                self.policy(*policy)?;
            }
            LabelExpr::Param { parameter: id } => {
                let valid = match parameters {
                    LabelParameters::Positional(len) => (id.0 as usize) < len,
                    LabelParameters::Query(params) => {
                        self.charge_scan(params.len())?;
                        params.iter().any(|p| p.id == *id)
                    }
                };
                require(valid, InvalidLabelParameter(*id))?
            }
            LabelExpr::Field { field } => {
                self.field_use(field)?;
            }
            LabelExpr::Existence { relation } => {
                self.relation(*relation)?;
            }
            LabelExpr::Join { terms } => {
                for term in terms {
                    self.label(term, parameters)?;
                }
            }
            LabelExpr::Dynamic | LabelExpr::Context { .. } => {}
        }
        Ok(())
    }
}

fn node_count(node: &TemplateNode) -> usize {
    1 + match node {
        TemplateNode::Fragment { children }
        | TemplateNode::Element { children, .. }
        | TemplateNode::Component { children, .. } => {
            children.iter().map(node_count).sum::<usize>()
        }
        _ => 0,
    }
}

pub(super) fn instruction_site<'a>(
    mut block: &'a Block,
    site: &InstructionSite,
) -> Check<&'a Operation> {
    let (path, remainder) = site.block_path.as_chunks::<2>();
    for pair in path {
        let op = &block
            .instructions
            .get(pair[0] as usize)
            .ok_or(InvalidLabelTarget)?
            .operation;
        block = match (op, pair[1]) {
            (Operation::Block { arm }, 0) => &arm.body,
            (Operation::If { yes, .. }, 0) => &yes.body,
            (Operation::If { no, .. }, 1) => &no.body,
            (Operation::Loop { body, .. }, 0) => body,
            (
                Operation::Switch {
                    default: Some(arm), ..
                },
                u32::MAX,
            ) => &arm.body,
            (Operation::Switch { arms, .. }, tag) => {
                &arms.get(&tag).ok_or(InvalidLabelTarget)?.body
            }
            _ => return Err(InvalidLabelTarget),
        };
    }
    require(remainder.is_empty(), InvalidLabelTarget)?;
    Ok(&block
        .instructions
        .get(site.instruction as usize)
        .ok_or(InvalidLabelTarget)?
        .operation)
}

/// Accepts a finite CSS number. A browser ignores one with a dot that no digit
/// follows.
pub(crate) fn is_svg_number(text: &str) -> bool {
    let digit_follows = |(_, after): (&str, &str)| after.starts_with(|c: char| c.is_ascii_digit());
    is_finite_decimal(text) && text.split_once('.').is_none_or(digit_follows)
}

/// Accepts the renderer's HTML surface and declared row components. SVG
/// uses its own grammar because it changes the namespace of its children.
fn allowed_tag(tag: &Text, native: bool) -> bool {
    const HTML: &str = "
        a abbr address area article aside audio b bdi bdo blockquote br button canvas caption
        cite code col colgroup data datalist dd del details dfn dialog div dl dt em fieldset
        figcaption figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr i img input ins kbd
        label legend li main map mark menu meter nav ol optgroup option output p picture pre
        progress q rp rt ruby s samp search section select selectedcontent slot small source
        span strong sub summary sup table tbody td template textarea tfoot th thead time tr
        track u ul var video wbr
    ";
    const COMPONENTS: &str = "
        cf-access cf-author cf-avatar cf-badge cf-button cf-card cf-cell-link cf-cfc-authorship cf-cfc-label
        cf-cfc-render-boundary cf-checkbox cf-chip cf-code-editor cf-collapsible cf-copy-button
        cf-custody-answer cf-drag-source cf-drop-zone cf-empty-state cf-fab cf-file cf-heading
        cf-hover-reveal cf-hstack cf-image-input cf-input cf-keybind cf-link-preview cf-list-item
        cf-map cf-markdown cf-message-input cf-pattern-install cf-people cf-person-input cf-principal
        cf-principal-input cf-profile-badge cf-progress cf-render cf-resizable-handle
        cf-resizable-panel
        cf-resizable-panel-group cf-screen cf-select cf-separator cf-space-act cf-submit-input
        cf-tab cf-tab-list cf-tab-panel cf-tabs cf-tags cf-text cf-textarea cf-theme cf-tones cf-url-param
        cf-vscroll cf-vstack
    ";
    let names = if native { HTML } else { COMPONENTS };
    names
        .split_ascii_whitespace()
        .any(|name| name.as_bytes() == tag.index_key())
}

fn literal_text(value: &Literal) -> Option<String> {
    let Literal::String { value } = value else {
        return None;
    };
    String::from_utf16(&value.to_utf16()).ok()
}

fn constant_sink(tag: &Text, name: &Text, value: &Literal, native: bool) -> bool {
    let Some(sink) = destination(name) else {
        return false;
    };
    if !attribute_sink(tag, name, &sink, native) {
        return false;
    }
    match sink {
        SinkClass::Style => literal_text(value).is_some_and(|s| crate::safe_style(&s)),
        SinkClass::Url => literal_text(value).is_some_and(|s| safe_url(&s)),
        SinkClass::Attribute => true,
        _ => false,
    }
}

/// Accepts calls in the notation of SVG, whose numbers have no unit.
fn drawing_transform(text: &str) -> bool {
    let separator = |c: char| c.is_ascii_whitespace() || c == ',';
    crate::css::calls(text, separator, |name, values| {
        let mut count = 0;
        values
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|v| !v.is_empty())
            .inspect(|_| count += 1)
            .all(is_svg_number)
            && match name {
                "translate" | "scale" => matches!(count, 1 | 2),
                "rotate" => matches!(count, 1 | 3),
                _ => false,
            }
    })
}

/// Whether an element belongs to a drawing. None of them is an HTML element.
pub fn drawing_element(tag: &Text) -> bool {
    matches!(
        tag.index_key(),
        b"svg"
            | b"g"
            | b"path"
            | b"circle"
            | b"rect"
            | b"line"
            | b"polyline"
            | b"polygon"
            | b"ellipse"
    )
}

/// Whether an element of a drawing can have a computed value for the attribute.
/// The role is fixed, because it says what kind of thing the drawing is.
pub fn computed_drawing_attribute(name: &Text) -> bool {
    let any = Literal::Bool { value: true };
    name.index_key() != b"role" && drawing_attribute(name, &any).is_some()
}

/// Whether an element of a drawing accepts this value of the attribute. The
/// answer is `None` for a name that no element of a drawing has.
pub fn drawing_attribute(name: &Text, value: &Literal) -> Option<bool> {
    let written = match value {
        Literal::Bool { value } if name.index_key() == b"aria-hidden" => Some(value.to_string()),
        value => literal_text(value),
    };
    let text = written.as_deref().unwrap_or_default();
    let valid = match name.index_key() {
        b"aria-hidden" => matches!(text, "true" | "false"),
        b"aria-label" => true,
        b"role" => matches!(text, "img" | "none" | "presentation"),
        b"fill" | b"stroke" => {
            !text.is_empty()
                && (text.bytes().all(|b| b.is_ascii_alphabetic())
                    || text.strip_prefix('#').is_some_and(|v| {
                        matches!(v.len(), 3 | 4 | 6 | 8) && v.bytes().all(|b| b.is_ascii_hexdigit())
                    }))
        }
        b"stroke-linecap" => matches!(text, "butt" | "round" | "square"),
        b"stroke-linejoin" => matches!(text, "round" | "bevel" | "miter"),
        b"opacity" | b"fill-opacity" | b"stroke-opacity" => {
            is_svg_number(text) && is_unit_decimal(text)
        }
        b"viewBox" | b"points" => {
            let mut values = text
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|v| !v.is_empty());
            let n = values.clone().count();
            (if name.index_key() == b"viewBox" {
                n == 4
            } else {
                n > 0 && n.is_multiple_of(2)
            }) && values.all(is_svg_number)
        }
        b"transform" => drawing_transform(text),
        b"d" => {
            text.starts_with(['M', 'm'])
                && text.bytes().all(|b| {
                    b.is_ascii_whitespace() || b"MmZzLlHhVvCcSsQqTtAaEe0123456789.,+-".contains(&b)
                })
        }
        b"width" | b"height" | b"cx" | b"cy" | b"r" | b"rx" | b"ry" | b"x" | b"y" | b"x1"
        | b"x2" | b"y1" | b"y2" | b"stroke-width" => is_svg_number(
            text.strip_suffix('%')
                .or_else(|| text.strip_suffix("px"))
                .unwrap_or(text),
        ),
        _ => return None,
    };
    Some(valid && written.is_some())
}

/// Accepts a name that a pattern may give a parameter of its page's URL. The
/// shell keeps `panel`, the `k` of a device link and every name that begins
/// with `cf-` for itself.
pub fn url_parameter(name: &str) -> bool {
    name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
        && !matches!(name, "panel" | "k")
        && !name.starts_with("cf-")
}

/// Matches the browser renderer's restrictions on named component properties.
pub fn safe_property(name: &Text) -> bool {
    matches!(destination(name), Some(SinkClass::Attribute))
}

fn attribute_sink(tag: &Text, name: &Text, sink: &SinkClass, native: bool) -> bool {
    let Some(expected) = destination(name) else {
        return false;
    };
    if tag.index_key() == b"form" && name.index_key().eq_ignore_ascii_case(b"action") {
        return false;
    }
    if tag.index_key().eq_ignore_ascii_case(b"a") {
        if name.index_key().eq_ignore_ascii_case(b"href") {
            return matches!(sink, SinkClass::InsideLink | SinkClass::OutsideLink);
        }
        if ["target", "download", "ping", "rel"]
            .iter()
            .any(|k| name.index_key().eq_ignore_ascii_case(k.as_bytes()))
        {
            return false;
        }
    }
    if *sink == SinkClass::BlobSource {
        return name.index_key() == b"src"
            && matches!(tag.index_key(), b"img" | b"audio" | b"video" | b"cf-file");
    }
    if let SinkClass::ComponentProperty { property } = sink {
        if !safe_property(property) {
            // The badge receives a profile binding. HTML's profile URL and
            // every other property sink keep their usual destination checks.
            return !native
                && tag.index_key() == b"cf-profile-badge"
                && name == property
                && name.index_key() == b"profile";
        }
        if native {
            // These are the native control properties admitted by the row renderer.
            const PROPERTIES: &[&[u8]] = &[
                b"checked",
                b"defaultChecked",
                b"defaultValue",
                b"disabled",
                b"indeterminate",
                b"multiple",
                b"readOnly",
                b"required",
                b"selected",
                b"value",
            ];
            return PROPERTIES.contains(&property.index_key())
                && name.index_key().eq_ignore_ascii_case(property.index_key());
        }
        return property == name;
    }
    *sink == expected
        || (expected == SinkClass::Attribute && matches!(sink, SinkClass::Trusted { .. }))
}

/// Attributes a new template can set on an HTML element, one element to a line.
/// The line `*` holds for every HTML element.
/// The browser renderer checks each write against an equal list.
///
/// An attribute is absent unless a view needs it. Many of the others act
/// outside the element: they open or cover it, move focus, fetch, or name
/// another element or window.
const ELEMENT_ATTRIBUTES: &str = include_str!("element-attributes.txt");

/// Lists the attributes every element and component accepts.
fn common_attribute(name: &[u8]) -> bool {
    matches!(
        name,
        b"class" | b"id" | b"role" | b"slot" | b"style" | b"title"
    ) || name.starts_with(b"aria-")
        || name.starts_with(b"data-")
}

/// Whether a new plan may set this attribute, which `constant_sink` or
/// `attribute_sink` has accepted. A constant has no `sink`.
fn listed_attribute(tag: &Text, name: &Text, sink: Option<&SinkClass>, native: bool) -> bool {
    let key = name.index_key().to_ascii_lowercase();
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/53
    // A `src` is loaded without a gesture, so it takes a stored file and never
    // an address.
    if key == b"src" {
        return sink == Some(&SinkClass::BlobSource);
    }
    if common_attribute(&key) || matches!(sink, Some(SinkClass::ComponentProperty { .. })) {
        return true;
    }
    if native {
        return ELEMENT_ATTRIBUTES.lines().any(|line| {
            let mut words = line.split_ascii_whitespace();
            words
                .next()
                .is_some_and(|w| w == "*" || w.as_bytes() == tag.index_key())
                && words.any(|w| w.as_bytes() == key)
        });
    }
    // A component receives a constant as a property.
    (sink.is_none() && destination(name) == Some(SinkClass::Attribute))
        || (tag.index_key(), name.index_key()) == (b"cf-markdown", b"content")
}

fn destination(name: &Text) -> Option<SinkClass> {
    // These ARIA attributes change how a screen reader presents elements
    // outside the one that carries them, which can belong to the shell or to
    // another view on the page.
    const BLOCKED: &[&[u8]] = &[
        b"__proto__",
        b"archive",
        b"aria-activedescendant",
        b"aria-flowto",
        b"aria-modal",
        b"aria-owns",
        b"attributionsrc",
        b"codebase",
        b"constructor",
        b"http-equiv",
        b"imagesrcset",
        b"innerhtml",
        b"innertext",
        b"is",
        b"outerhtml",
        b"outertext",
        b"ping",
        b"prototype",
        b"srcdoc",
        b"srcset",
        b"textcontent",
        b"form",
        b"formaction",
    ];
    const URLS: &[&[u8]] = &[
        b"action",
        b"background",
        b"cite",
        b"data",
        b"href",
        b"longdesc",
        b"manifest",
        b"poster",
        b"profile",
        b"src",
        b"usemap",
        b"xlink:href",
    ];
    let name = name.index_key();
    if !name
        .first()
        .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        || !name
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(c))
        || name
            .get(..2)
            .is_some_and(|start| start.eq_ignore_ascii_case(b"on"))
        || BLOCKED.iter().any(|key| name.eq_ignore_ascii_case(key))
    {
        None
    } else if URLS.iter().any(|key| name.eq_ignore_ascii_case(key)) {
        Some(SinkClass::Url)
    } else if name.eq_ignore_ascii_case(b"style") {
        Some(SinkClass::Style)
    } else {
        Some(SinkClass::Attribute)
    }
}

/// Checks the URL grammar shared by static templates and display holes.
pub fn safe_url(text: &str) -> bool {
    if text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let text = text.to_ascii_lowercase();
    if text.starts_with('/') && !text.starts_with("//")
        || ["./", "../", "#", "mailto:"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let Some(rest) = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.parse::<u16>().is_err() {
            return false;
        }
        host
    } else {
        authority
    };
    host.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) && (host.parse::<std::net::Ipv4Addr>().is_ok()
        || host.ends_with(|c: char| c.is_ascii_alphabetic()))
}
