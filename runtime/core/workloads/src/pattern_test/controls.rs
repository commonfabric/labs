//! Accessible names and event arguments from the active template projection.

use super::*;
use commonfabric_core_exec::{
    availability::Reason,
    eval::{OutputRow, constant_datum},
};

/// Submit fields are addressed by name. A message belongs to one mounted input.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Draft {
    Field(String),
    Message(TemplateId, commonfabric_core_ir::identity::Id, String),
}

/// Returns the arm of a region that `selector` shows. An unavailable condition
/// shows none (LANG-92).
pub(super) fn selected_arm(selector: &Datum) -> Result<Option<u32>> {
    Ok(Some(match &*selector.value {
        Value::Bool(b) => u32::from(*b),
        Value::Enum(n) | Value::Union { tag: n, .. } => *n,
        Value::Int(n) => u32::try_from(*n).map_err(debug)?,
        Value::Some(_) => 1,
        Value::Undefined => 0,
        Value::Reason(_) => return Ok(None),
        _ => return Err("invalid region selector".into()),
    }))
}

#[derive(serde::Deserialize)]
struct Observation {
    role: String,
    name: String,
    all: bool,
    property: String,
    style: Option<String>,
}

/// A component in a template instance. Child indexes follow the static
/// template tree, so a sibling list changing length cannot shift them.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Toggle {
    row: commonfabric_core_ir::identity::Id,
    template: TemplateId,
    path: Vec<usize>,
    field: &'static str,
}

/// One event a person's press on a control sends, with the data the control
/// gives it, as the browser host would deliver it.
#[derive(Clone)]
struct PressEvent<'a> {
    binding: &'a EventBinding,
    data: Map<String, Json>,
    /// A state field the view does not bind, which the component flips and
    /// keeps itself.
    kept: Option<(Toggle, bool)>,
}

/// What a page shows in the place of a list that could not be computed. The
/// renderer in `runtime/client` uses the same words.
const FAILED_LIST: &str = "This list is not available.";

/// What a part of the view gives to the element around it.
#[derive(Default)]
struct Shown {
    text: String,
    /// Its share of an accessible name. Text hidden from assistive technology
    /// is absent, and a drawing gives its label.
    name: String,
}

impl Shown {
    fn push(&mut self, next: Self) {
        self.text.push_str(&next.text);
        self.name.push_str(&next.name);
    }
}

/// Slots belong to the nearest rendered element. A fragment or the active
/// arm of a region passes the parent's slots through to its children.
struct Slots<'a> {
    /// The accessible name of the children in the default slot.
    own: String,
    collapsible: bool,
    toggle: Option<PressEvent<'a>>,
}

struct RenderedControl<'a> {
    tag: String,
    template: TemplateId,
    attributes: &'a PlanTable<Text, Attribute>,
    children: &'a [TemplateNode],
    content: String,
    role: String,
    name: String,
    events: &'a PlanTable<Text, EventBinding>,
    row: &'a OutputRow,
    /// The events a press sends, where the control's own component sends
    /// them rather than its `click`, `submit` or `cf-submit` binding.
    presses: Option<Vec<PressEvent<'a>>>,
}

impl RenderedControl<'_> {
    fn matches(&self, role: &str, name: &str) -> bool {
        // A named role such as "option" must not select unrelated DOM tags.
        (!role.is_empty() && self.role == role && self.name == name)
            || (name.is_empty() && self.tag == role)
    }
}

struct Tree<'a> {
    plan: &'a ExecutablePlan,
    projection: &'a client::views::Delivered,
    public: TimedLabel,
    controls: Vec<RenderedControl<'a>>,
    /// The parts that the view shows. Their controls are not in `controls`.
    parts: Vec<SubPlanUseId>,
    path: Vec<usize>,
}

impl<'a> Tree<'a> {
    fn constant(&self, id: ConstantId) -> Result<Datum> {
        let Constant::Value { value, .. } = &self.plan.constants[id.0 as usize] else {
            return Err("expected a value".into());
        };
        Ok(constant_datum(value, &self.public))
    }
    fn hole(&self, row: &'a OutputRow, t: TemplateId, h: HoleId) -> Result<&'a Datum> {
        row.field(self.plan.templates[&t].holes[&h].field)
            .map_err(debug)
    }
    fn attribute(&self, node: &RenderedControl, name: &str) -> Result<(TypeId, Datum)> {
        let attr = node
            .attributes
            .get(&Text::from(name))
            .ok_or_else(|| format!("missing rendered property `{name}`"))?;
        self.value(node.row, node.template, attr)
    }

    fn value(&self, row: &OutputRow, t: TemplateId, attr: &Attribute) -> Result<(TypeId, Datum)> {
        Ok(match attr {
            Attribute::Constant { value } => {
                let Constant::Value { ty, .. } = self.plan.constants[value.0 as usize] else {
                    return Err("expected a value".into());
                };
                (ty, self.constant(*value)?)
            }
            Attribute::Hole { hole } | Attribute::Named { hole, .. } => {
                let slot = &self.plan.templates[&t].holes[hole];
                (slot.ty, row.field(slot.field).map_err(debug)?.clone())
            }
        })
    }

    /// Returns the characters the page shows for a scalar and nothing for an
    /// absent value.
    fn display(&self, row: &OutputRow, t: TemplateId, attr: &Attribute) -> Result<String> {
        let (ty, datum) = self.value(row, t, attr)?;
        Ok(commonfabric_core_exec::cfc::disclosure_text(self.plan, ty, &datum).unwrap_or_default())
    }

    // Only observations of the delivered, labeled projection can establish
    // authorship. A sender name or a literal child contributes no evidence.
    fn authorship(&self, node: &RenderedControl, labels: &LabelDictionary) -> Result<Json> {
        use commonfabric_core_kernel::{
            IntegrityAtom, IntegrityPattern, integrity_satisfies_floor,
        };
        let (_, value) = self.attribute(node, "value")?;
        let evidence = labels.resolve(&value.label).map_err(debug)?.integrity();
        if !evidence
            .iter()
            .any(|atom| matches!(atom, IntegrityAtom::AuthoredBy { .. }))
        {
            return Ok(json!("unknown"));
        }
        let (_, author) = self.attribute(node, "author")?;
        let Value::Principal(id) = &*author.value else {
            return Ok(json!("unverified"));
        };
        let requirement = [IntegrityPattern::AuthoredBy {
            sender: Some(text(id)),
            message_id: None,
        }];
        let matches = |v: &Datum| -> Result<bool> {
            Ok(integrity_satisfies_floor(
                labels.resolve(&v.label).map_err(debug)?.integrity(),
                &requirement,
                &Default::default(),
            ))
        };
        if !matches(&value)? {
            return Ok(json!("unverified"));
        }
        let flag = |name: &str| -> Result<bool> {
            if !node.attributes.contains_key(&Text::from(name)) {
                return Ok(false);
            }
            match *self.attribute(node, name)?.1.value {
                Value::Bool(flag) => Ok(flag),
                _ => Err(format!("expected boolean {name}")),
            }
        };
        if !flag("verifyTextIntegrity")? {
            return Ok(json!("verified"));
        }
        if !node
            .attributes
            .contains_key(&Text::from("requiredTextIntegrity"))
        {
            return Ok(json!("unverified"));
        }
        let (_, claim) = self.attribute(node, "requiredTextIntegrity")?;
        let Value::Record(fields) = &*claim.value else {
            return Err("expected authorship claim".into());
        };
        if !matches!(fields.get(&0).map(|kind| &*kind.value), Some(Value::Text(kind)) if kind.index_key()==b"authored-by")
            || !matches!(fields.get(&1),Some(subject) if subject.value == author.value)
        {
            return Ok(json!("unverified"));
        }
        let literal = flag("allowLiteralText")?;
        let mut pending: Vec<_> = node.children.iter().collect();
        while let Some(child) = pending.pop() {
            match child {
                TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => {
                    pending.extend(children)
                }
                TemplateNode::Text { .. } if literal => {}
                TemplateNode::Hole { hole }
                    if matches(self.hole(node.row, node.template, *hole)?)? => {}
                _ => return Ok(json!("unverified")),
            }
        }
        Ok(json!("verified"))
    }

    fn property(
        &self,
        node: &RenderedControl,
        query: &Observation,
        labels: &LabelDictionary,
    ) -> Result<Json> {
        let name = match query.property.as_str() {
            "authorshipState" if node.tag == "cf-cfc-authorship" => {
                return self.authorship(node, labels);
            }
            "className" => "class",
            "textContent" => return Ok(json!(node.content)),
            name => name,
        };
        let (ty, datum) = self.attribute(node, name)?;
        let shape = match name {
            "requiredTextIntegrity" => Shape::Record(Map::from([
                ("kind".into(), Shape::String),
                ("subject".into(), Shape::Opaque),
            ])),
            "maxConfidentiality" => Shape::Array(Box::new(Shape::Opaque)),
            _ => Shape::Opaque,
        };
        let rendered = value::project(self.plan, ty, &datum, &shape)?;
        if let Some(key) = &query.style {
            let css = rendered.as_str().ok_or("expected inline style text")?;
            return inline_style(css, key).map(Json::String);
        }
        Ok(rendered)
    }

    fn render(
        plan: &'a ExecutablePlan,
        projection: &'a client::views::Delivered,
        view: ViewId,
        public: TimedLabel,
    ) -> Result<Self> {
        let t = plan.views[&view].template.ok_or("missing template")?;
        let row = projection[&(plan.views[&view].query, 0)]
            .iter()
            .flat_map(|output| &output.rows)
            .next()
            .ok_or("empty view")?;
        let mut tree = Self {
            plan,
            projection,
            public,
            controls: vec![],
            parts: vec![],
            path: vec![],
        };
        tree.visit(row, t, &plan.templates[&t].root, None)?;
        Ok(tree)
    }

    fn visit(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        node: &'a TemplateNode,
        mut parent: Option<&mut Slots<'a>>,
    ) -> Result<Shown> {
        let mut default_text = |text: String| {
            if let Some(slots) = &mut parent {
                slots.own.push_str(&text);
            }
            Ok(Shown {
                name: text.clone(),
                text,
            })
        };
        let (tag, attributes, events, children) = match node {
            TemplateNode::Text { value } => return default_text(text(value)),
            TemplateNode::Hole { hole } => {
                return default_text(self.display(row, t, &Attribute::Hole { hole: *hole })?);
            }
            TemplateNode::Region {
                selector,
                arms,
                default,
            } => {
                let Some(arm) = selected_arm(self.hole(row, t, *selector)?)? else {
                    return Ok(Shown::default());
                };
                let Some(&child) = arms.get(&arm).or(default.as_ref()) else {
                    return Ok(Shown::default());
                };
                return self.visit(row, child, &self.plan.templates[&child].root, parent);
            }
            TemplateNode::Fragment { children } => return self.children(row, t, children, parent),
            TemplateNode::Element {
                tag,
                attributes,
                events,
                children,
            } => (tag, attributes, events, children),
            TemplateNode::Component {
                component,
                properties,
                events,
                children,
            } => (component, properties, events, children),
            TemplateNode::List {
                view, item, window, ..
            } => {
                let slot = client::views::window_id(self.plan, window).map_err(debug)?;
                let query = self.plan.views[view].query;
                let output = self
                    .projection
                    .get(&(query, slot))
                    .ok_or("missing list projection")?;
                let output = match output {
                    Ok(output) => output,
                    // The page still waits for these (VIEW-79).
                    Err(failure) if matches!(failure.reason, Reason::Pending | Reason::Syncing) => {
                        return Ok(Shown::default());
                    }
                    Err(_) => return default_text(FAILED_LIST.into()),
                };
                let mut content = Shown::default();
                for item_row in &output.rows {
                    content.push(self.visit(
                        item_row,
                        *item,
                        &self.plan.templates[item].root,
                        parent.as_deref_mut(),
                    )?);
                }
                return Ok(content);
            }
            TemplateNode::Application { sub_plan, .. } => {
                self.parts.push(*sub_plan);
                return Ok(Shown::default());
            }
            // A control selector is scoped to the selected instance.
            TemplateNode::MemberView { .. } | TemplateNode::Guest { .. } => {
                return Ok(Shown::default());
            }
        };
        let attr = |name: &str| -> Result<Option<String>> {
            attributes
                .get(&Text::from(name))
                .map(|attr| self.display(row, t, attr))
                .transpose()
        };
        if attr("hidden")?.is_some_and(|s| s != "false") {
            return Ok(Shown::default());
        }
        if attr("aria-hidden")?.as_deref() == Some("true") {
            // Assistive technology finds no control here. The text is still
            // on the screen.
            let found = (self.controls.len(), self.parts.len());
            let text = self.children(row, t, children, None)?.text;
            self.controls.truncate(found.0);
            self.parts.truncate(found.1);
            return Ok(Shown {
                text,
                name: String::new(),
            });
        }
        // An absent or undefined attribute is false.
        let flag = |name: &str| -> Result<bool> {
            Ok(attr(name)?.is_some_and(|v| !v.is_empty() && v != "false"))
        };
        let tag_name = text(tag);
        // A chip and a list item draw their own button, so a press reaches
        // the events the component sends for it (CLIENT-30).
        let press = |order: &[(&str, Option<(&str, Json)>)]| -> Vec<PressEvent<'a>> {
            order
                .iter()
                .filter_map(|(event, data)| {
                    events.get(&Text::from(*event)).map(|binding| PressEvent {
                        binding,
                        data: data
                            .iter()
                            .map(|(name, value)| (name.to_string(), value.clone()))
                            .collect(),
                        kept: None,
                    })
                })
                .collect()
        };
        // A literal initializes the component once. Only a hole keeps
        // writing the state from the view on later renders.
        let kept = |field: &'static str| -> Result<Option<(Toggle, bool)>> {
            if attributes
                .get(&Text::from(field))
                .is_some_and(|a| a.hole().is_some())
            {
                return Ok(None);
            }
            Ok(Some((
                Toggle {
                    row: row.id,
                    template: t,
                    path: self.path.clone(),
                    field,
                },
                flag(field)?,
            )))
        };
        let disabled_item = tag_name == "cf-list-item" && flag("disabled")?;
        let presses = match tag_name.as_str() {
            "cf-chip" if flag("interactive")? => {
                Some(press(&[("cf-click", None), ("click", None)]))
            }
            "cf-list-item" if disabled_item => Some(vec![]),
            "cf-list-item" => {
                let expand = flag("expandable")?
                    .then(|| -> Result<_> { Ok(("expanded", json!(!flag("expanded")?))) })
                    .transpose()?;
                let mut order = vec![];
                if let Some(data) = expand {
                    order.push(("cf-expand", Some(data)));
                }
                order.extend([("cf-click", None), ("click", None)]);
                let mut presses = press(&order);
                for p in &mut presses {
                    if p.data.contains_key("expanded") {
                        p.kept = kept("expanded")?;
                    }
                }
                Some(presses)
            }
            _ => None,
        };
        let role =
            attr("role")?.unwrap_or_else(|| default_role(&tag_name, presses.is_some()).into());
        // A blank `aria-label` leaves the name to the content.
        let label = attr("aria-label")?.filter(|l| !l.trim().is_empty());
        // The component shows its label where no child text overrides it.
        let shown = match tag_name.as_str() {
            "cf-chip" | "cf-list-item" => attr("label")?.filter(|l| !l.is_empty()),
            _ => None,
        };
        let removable = tag_name == "cf-chip" && flag("removable")?;
        // Pressing a collapsible's trigger toggles the collapsible.
        let toggle = if tag_name == "cf-collapsible" && !flag("disabled")? {
            events
                .get(&Text::from("cf-toggle"))
                .map(|binding| -> Result<_> {
                    Ok(PressEvent {
                        binding,
                        data: [("open".to_string(), json!(!flag("open")?))].into(),
                        kept: kept("open")?,
                    })
                })
                .transpose()?
        } else {
            None
        };
        let slot = attr("slot")?;
        let index = self.controls.len();
        self.controls.push(RenderedControl {
            tag: tag_name.clone(),
            children,
            template: t,
            attributes,
            role,
            events,
            row,
            name: String::new(),
            content: String::new(),
            presses,
        });
        let mut slots = Slots {
            own: String::new(),
            collapsible: tag_name == "cf-collapsible",
            toggle,
        };
        let slotted = matches!(
            tag_name.as_str(),
            "cf-collapsible" | "cf-chip" | "cf-list-item"
        );
        let mut content = self.children(row, t, children, slotted.then_some(&mut slots))?;
        let own = slots.own;
        let inner = std::mem::take(&mut content.name);
        content.name = match &label {
            Some(label) if tag_name == "svg" => label.clone(),
            _ => inner.clone(),
        };
        if let Some(parent) = parent {
            match slot.as_deref() {
                None | Some("") => parent.own.push_str(&content.name),
                Some("trigger") if parent.collapsible && !disabled_item => {
                    let trigger = &mut self.controls[index];
                    if trigger.role.is_empty() {
                        trigger.role = "button".into();
                    }
                    // The trigger sends its own events before its click
                    // reaches the collapsible.
                    let mut presses = trigger
                        .presses
                        .take()
                        .unwrap_or_else(|| press(&[("click", None)]));
                    presses.extend(parent.toggle.clone());
                    trigger.presses = Some(presses);
                }
                _ => {}
            }
        }
        let named = match tag_name.as_str() {
            "cf-chip" | "cf-list-item" if own.trim().is_empty() => shown.unwrap_or_default(),
            "cf-chip" | "cf-list-item" => own,
            _ => inner,
        };
        let node = &mut self.controls[index];
        node.name = label
            .as_deref()
            .unwrap_or(&named)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        node.content.clone_from(&content.text);
        if removable {
            // The chip's remove button is named after the chip.
            let name = format!("Remove {}", node.name).trim_end().to_string();
            self.controls.push(RenderedControl {
                tag: String::new(),
                children: &[],
                template: t,
                attributes,
                role: "button".into(),
                events,
                row,
                name,
                content: String::new(),
                presses: Some(press(&[("cf-remove", None)])),
            });
        }
        Ok(content)
    }

    fn children(
        &mut self,
        row: &'a OutputRow,
        t: TemplateId,
        children: &'a [TemplateNode],
        mut slots: Option<&mut Slots<'a>>,
    ) -> Result<Shown> {
        let mut result = Shown::default();
        for (slot_index, child) in children.iter().enumerate() {
            self.path.push(slot_index);
            let content = self.visit(row, t, child, slots.as_deref_mut())?;
            self.path.pop();
            result.push(content);
        }
        Ok(result)
    }
}

/// The role of an element that states none.
pub(super) fn default_role(tag: &str, interactive: bool) -> &'static str {
    match tag {
        "input" | "textarea" | "cf-principal-input" | "cf-message-input" | "cf-input"
        | "cf-textarea" | "cf-submit-input" => "textbox",
        "button" | "cf-button" | "cf-list-item" => "button",
        "cf-chip" if interactive => "button",
        "a" => "link",
        "select" => "combobox",
        _ => "",
    }
}

/// Reads author-supplied declarations. No stylesheet or layout participates.
fn inline_style(css: &str, key: &str) -> Result<String> {
    let mut name = String::new();
    for ch in key.chars() {
        if ch.is_ascii_uppercase() && !key.starts_with("--") {
            name.push('-');
            name.push(ch.to_ascii_lowercase());
        } else {
            name.push(ch);
        }
    }
    css.split(';')
        .rev()
        .filter_map(|part| part.split_once(':'))
        .find(|(property, _)| property.trim() == name)
        .map(|(_, value)| value.trim().to_owned())
        .ok_or_else(|| format!("missing inline style `{key}`"))
}

impl Runner<'_> {
    /// Returns the view that shows the pattern in a browser.
    fn presentation(&self, index: usize) -> Option<ViewId> {
        let source = self.instances[index].source;
        let root = &source.plans.last().unwrap().root;
        self.instances[index]
            .plan
            .verified()
            .interface
            .web_presentation()
            .or_else(|| {
                source.names[&ScopeName::View]
                    .get(&format!("{root}.[UI]"))
                    .copied()
                    .map(ViewId)
            })
    }

    fn control_projection(
        &mut self,
        actor: usize,
        index: usize,
    ) -> Result<(ViewId, client::views::Delivered, execution::Snapshot)> {
        let view = self.presentation(index).ok_or("pattern has no view")?;
        let (projection, snapshot) = self.projection(actor, index, view, None)?;
        Ok((view, projection, snapshot))
    }

    /// Renders the view of every instance that computes a style, for each
    /// session that can read it, and reports a declaration that no style can
    /// hold. On a server, such a view shows nothing, which a test that reads
    /// only outputs would miss. This runs no rule and starts no request.
    pub(super) fn check_styles(&mut self) -> Result<()> {
        for index in 0..self.instances.len() {
            let computed = self.instances[index]
                .plan
                .verified()
                .templates
                .values()
                .flat_map(|template| template.holes.values())
                .any(|hole| hole.sink == SinkClass::Style);
            let Some(view) = self.presentation(index).filter(|_| computed) else {
                continue;
            };
            for actor in 0..self.session_principals.len() {
                // Another refusal, such as a missing role, is for a step to expect.
                match self.look(actor, index, view) {
                    Err(error) if error.starts_with(execution::REFUSED_STYLE) => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub(super) fn observe(&mut self, actor: usize, index: usize, params: Json) -> Result<Json> {
        let query: Observation = serde_json::from_value(params).map_err(debug)?;
        let (view, projection, _) = self.control_projection(actor, index)?;
        let plan = self.instances[index].plan.verified();
        let tree = Tree::render(&plan, &projection, view, self.labels.public())?;
        let found = tree
            .controls
            .iter()
            .filter(|c| c.matches(&query.role, &query.name));
        let mut found = found.peekable();
        if (query.all || query.property == "count") && found.peek().is_none() {
            self.absent(index, &tree.parts, &query.role, &query.name)?;
        }
        if query.property == "count" {
            return Ok(json!(found.count() as f64));
        }
        if query.all {
            return found
                .map(|c| tree.property(c, &query, &self.labels))
                .collect::<Result<Vec<_>>>()
                .map(Json::Array);
        }
        let hit = found.next().ok_or_else(|| {
            let hint = self.parts_hint(index, &tree.parts, &query.role, &query.name);
            format!("control not found{hint}")
        })?;
        if found.next().is_some() {
            return Err("ambiguous control".into());
        }
        tree.property(hit, &query, &self.labels)
    }

    pub(super) fn activate(
        &mut self,
        actor: usize,
        target: &Control,
        action: &Activation,
        review: Option<&UiContract>,
    ) -> Result<Option<Disposition>> {
        let index = target.instance;
        let value = if let Activation::Fill(e) = action {
            Some(self.eval(actor, e, &mut vec![])?)
        } else {
            None
        };
        let supplier = self.supplier(actor)?;
        let (view, projection, snapshot) = self.control_projection(actor, index)?;
        // A press can send several events, so the runner stays free for them.
        let installed = self.instances[index].plan.clone();
        let plan = installed.verified();
        // All events of this gesture read the row and session of the same projection.
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            &plan,
            &snapshot.world,
            &snapshot.session,
            &snapshot.identity,
            &bindings,
            &authority,
        );
        let tree = Tree::render(&plan, &projection, view, self.labels.public())?;
        let mut found = tree
            .controls
            .iter()
            .filter(|c| c.matches(&target.role, &target.name));
        let hit = found.next();
        if hit.is_none() && matches!(action, Activation::Lacks) {
            self.absent(index, &tree.parts, &target.role, &target.name)?;
            return Ok(None);
        }
        let visible = || {
            tree.controls
                .iter()
                .filter(|c| !c.role.is_empty())
                .map(|c| format!("{} {:?}", c.role, c.name))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let RenderedControl {
            tag,
            template,
            attributes,
            events,
            row,
            name,
            presses,
            ..
        } = hit.ok_or_else(|| {
            let hint = self.parts_hint(index, &tree.parts, &target.role, &target.name);
            format!("control not found; received [{}]{hint}", visible())
        })?;
        if matches!(action, Activation::Lacks) || found.next().is_some() {
            return Err(format!(
                "unexpected or ambiguous control; received [{}]",
                visible()
            ));
        }
        // The remove button that a chip draws has no tag.
        let component = tag.is_empty() || tag.contains('-');
        if matches!(action, Activation::Press(Some(_))) && component {
            return Err(format!(
                "`at` needs a native element, and {} {name:?} belongs to a component, which sends \
                 no place",
                target.role
            ));
        }
        if let Some(contract) = review {
            let output = projection[&(plan.views[&view].query, 0)].as_ref();
            let root = &output.map_err(|_| "missing view")?.rows[0];
            let declared = events.get(&Text::from("click")).and_then(|event| {
                let EventBindingTarget::Reviewed { node, .. } = event.target else {
                    return None;
                };
                plan.templates[template].reviewed_action(node, &plan.constants)
            });
            if !std::ptr::eq(*row, root)
                || !matches!(tag.as_str(), "button" | "cf-button")
                || !declared.is_some_and(|(_, actual)| &actual == contract)
            {
                return Ok(Some(execution::refused(ReasonClass::Evidence)));
            }
        }
        let reviewed = events
            .values()
            .any(|binding| matches!(binding.target, EventBindingTarget::Reviewed { .. }));
        if reviewed
            && matches!(action, Activation::Press(_))
            && let Some(attr) = attributes.get(&Text::from("disabled"))
        {
            let disabled = match attr {
                Attribute::Constant { value } => tree.constant(*value)?,
                Attribute::Hole { hole } | Attribute::Named { hole, .. } => {
                    tree.hole(row, *template, *hole)?.clone()
                }
            };
            if !matches!(*disabled.value, Value::Bool(false) | Value::Undefined) {
                return Ok(Some(execution::refused(ReasonClass::Evidence)));
            }
        }
        // A pointer also goes down and up on a native element, at its place. The
        // element's own click has that place too, and the click then toggles a
        // collapsible. A reviewed click follows on its own path.
        let mut presses = presses.clone();
        let mut then_review = false;
        let mut place = Map::new();
        if let Activation::Press(Some([x, y])) = action
            && !tag.contains('-')
        {
            place = Map::from([
                ("fractionX".to_string(), json!(x)),
                ("fractionY".to_string(), json!(y)),
            ]);
            let own = |event: &str| {
                let binding = events.get(&Text::from(event))?;
                let data = place.clone();
                Some(PressEvent {
                    binding,
                    data,
                    kept: None,
                })
            };
            let mut pointed: Vec<_> = ["pointerdown", "pointerup"]
                .into_iter()
                .filter_map(own)
                .collect();
            if let Some(clicks) = presses {
                pointed.extend(clicks.into_iter().map(|mut press| {
                    if events.values().any(|e| std::ptr::eq(e, press.binding)) {
                        press.data.clone_from(&place);
                    }
                    press
                }));
                presses = Some(pointed);
            } else {
                then_review = reviewed;
                if !reviewed {
                    pointed.extend(own("click"));
                }
                presses = (!pointed.is_empty()).then_some(pointed);
            }
        }
        if let (Activation::Press(_), Some(presses), None) = (action, presses, review) {
            // Each event the press sends is its own gesture, as in the
            // browser. They read the row as the press found it, and the
            // first one refused ends the press.
            let mut gestures = vec![];
            for press in presses {
                let EventBindingTarget::Handler { handler } = press.binding.target else {
                    return Err("unresolved control binding".into());
                };
                let TypeDef::Row { fields } =
                    &plan.types[press.binding.argument_row_type.0 as usize]
                else {
                    return Err("expected an event row".into());
                };
                let mut args = PlanTable::new();
                for (&id, argument) in &press.binding.arguments {
                    let datum = match argument {
                        EventArgument::Column { field } => {
                            row.field(*field).map_err(debug)?.clone()
                        }
                        EventArgument::Constant { value } => tree.constant(*value)?,
                        EventArgument::Compute { function } => evaluator
                            .event_capture(
                                *function,
                                *template,
                                Some(row),
                                &mut self.labels,
                                &mut Default::default(),
                            )
                            .map_err(debug)?,
                        EventArgument::Payload { name } => {
                            let name = text(name);
                            let next;
                            let v = if let Some((toggle, initial)) = &press.kept
                                && toggle.field == name
                            {
                                let state = self
                                    .toggled
                                    .entry((actor, index, toggle.clone()))
                                    .or_insert(*initial);
                                *state = !*state;
                                next = json!(*state);
                                &next
                            } else {
                                match press.data.get(&name) {
                                    Some(sent) => sent,
                                    // As in the browser, the event has no such value.
                                    None if fields[&id].optional => continue,
                                    None => return Err(format!("missing field {name}")),
                                }
                            };
                            value::datum(&plan, fields[&id].ty, v, &tree.public)?
                        }
                        _ => return Err("unresolved event argument".into()),
                    };
                    args.insert(id.0, datum);
                }
                gestures.push((
                    handler,
                    Datum::new(Value::Record(args), tree.public.clone()),
                ));
            }
            let mut outcome = None;
            for (handler, arg) in gestures {
                let disposition = self.send(actor, index, handler, arg, execution::Cause::Page)?;
                let committed = matches!(disposition, Disposition::Committed { .. });
                outcome = Some(disposition);
                if !committed {
                    return Ok(outcome);
                }
            }
            if !then_review {
                return Ok(outcome);
            }
        }
        let send = tag == "cf-message-input" && events.contains_key(&Text::from("cf-send"));
        let draft = if send {
            Draft::Message(*template, row.id, name.clone())
        } else {
            Draft::Field(name.clone())
        };
        let key = (actor, index, draft);
        let (bindings, payload) = if let Some(v) = &value {
            if tag == "cf-principal-input"
                && v.as_str()
                    .is_none_or(|s| commonfabric_core_identity::parse_mldsa65_did(s).is_err())
            {
                return Ok(None);
            }
            self.staged.insert(key.clone(), v.clone());
            let bound = |name: &str| events.get(&Text::from(name));
            // In the browser, a text component announces an edit as `cf-input`
            // and then lets the native `input` event through.
            let component = matches!(tag.as_str(), "cf-input" | "cf-textarea");
            let bindings = match (bound("cf-input"), bound("input")) {
                (Some(edit), Some(native)) if component => vec![edit, native],
                (edit, native) => {
                    let Some(binding) = native
                        .or(edit)
                        .or_else(|| bound("change"))
                        .or_else(|| bound("cf-change"))
                    else {
                        return Ok(None);
                    };
                    vec![binding]
                }
            };
            (bindings, &[][..])
        } else if send {
            (vec![&events[&Text::from("cf-send")]], &["message"][..])
        } else if let Some(binding) = events
            .get(&Text::from("click"))
            .or_else(|| events.get(&Text::from("submit")))
        {
            // The browser maps detail.value to the same staged text as text and value.
            let fields: &[&str] = if tag == "cf-submit-input" {
                &["text", "value", "detail"]
            } else {
                &[]
            };
            (vec![binding], fields)
        } else {
            (
                vec![
                    events
                        .get(&Text::from("cf-submit"))
                        .ok_or("no activation binding")?,
                ],
                &["value"][..],
            )
        };
        // Every event reads the row as the edit found it, and the first one
        // refused ends the edit.
        let mut gestures = vec![];
        for binding in bindings {
            let (handler, review) = match &binding.target {
                EventBindingTarget::Handler { handler } => (*handler, None),
                EventBindingTarget::Reviewed {
                    handler,
                    node,
                    discloses,
                } if matches!(action, Activation::Press(_)) => {
                    let definition = &plan.templates[template];
                    let (_, contract) = definition
                        .reviewed_action(*node, &plan.constants)
                        .ok_or("missing reviewed action declaration")?;
                    let owner = if definition.view == view {
                        self.instances[index].id
                    } else {
                        *row.id.as_bytes()
                    };
                    let mut disclosed = commonfabric_core_kernel::trusted::Values::new();
                    for hole in discloses {
                        let value = tree.hole(row, *template, *hole)?;
                        let ty = definition.holes[hole].ty;
                        let Some(shown) =
                            commonfabric_core_exec::cfc::disclosure_text(&plan, ty, value)
                        else {
                            return Ok(Some(execution::refused(ReasonClass::Evidence)));
                        };
                        disclosed.insert(hole.0.to_string(), shown);
                    }
                    (
                        *handler,
                        Some(gesture::Surface::Template {
                            hash: template_hash(definition).map_err(debug)?,
                            node: *node,
                            owner,
                            contract,
                            disclosed,
                        }),
                    )
                }
                _ => return Err("unresolved control binding".into()),
            };
            let TypeDef::Row { fields } = &plan.types[binding.argument_row_type.0 as usize] else {
                return Err("expected an event row".into());
            };
            let mut args = PlanTable::new();
            for (&id, argument) in &binding.arguments {
                let datum = match argument {
                    EventArgument::Column { field } => row.field(*field).map_err(debug)?.clone(),
                    EventArgument::Constant { value } => tree.constant(*value)?,
                    EventArgument::Compute { function } => evaluator
                        .event_capture(
                            *function,
                            *template,
                            Some(row),
                            &mut self.labels,
                            &mut Default::default(),
                        )
                        .map_err(debug)?,
                    EventArgument::Payload { name } => {
                        let sent = match (&value, payload) {
                            (Some(v), _) => Some(v),
                            (_, [])
                                if !component
                                    && matches!(name.index_key(), b"fractionX" | b"fractionY") =>
                            {
                                place.get(&text(name))
                            }
                            (_, []) => self.staged.get(&(actor, index, Draft::Field(text(name)))),
                            (_, fields)
                                if fields.iter().any(|f| name.index_key() == f.as_bytes()) =>
                            {
                                self.staged.get(&key)
                            }
                            _ => None,
                        };
                        let v = match sent {
                            Some(sent) => sent,
                            None if fields[&id].optional => continue,
                            None => return Err(format!("missing field {}", text(name))),
                        };
                        value::datum(&plan, fields[&id].ty, v, &supplier)?
                    }
                    _ => return Err("unresolved event argument".into()),
                };
                args.insert(id.0, datum);
            }
            gestures.push((
                handler,
                Datum::new(Value::Record(args), supplier.clone()),
                review,
            ));
        }
        let mut outcome = None;
        for (handler, argument, review) in gestures {
            let disposition = self.send(
                actor,
                index,
                handler,
                argument,
                review.map_or(execution::Cause::Page, execution::Cause::Reviewed),
            )?;
            let committed = matches!(disposition, Disposition::Committed { .. });
            outcome = Some(disposition);
            if !committed {
                break;
            }
        }
        if matches!(outcome, Some(Disposition::Committed { .. })) && send && value.is_none() {
            self.staged.remove(&key);
        }
        Ok(outcome)
    }
}
