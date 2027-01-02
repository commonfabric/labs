//! Declarative templates, typed holes, and event bindings.

use super::*;

identifiers!(u32; HoleId);

record! {
    TemplateDef {
        view: ViewId,
        root: TemplateNode,
        holes: PlanTable<HoleId, Hole>,
    }
}

// Registrations can outlive their scene. Share the verified tree in
// the browser, where the plan and render batch belong to one instance.
commonfabric_core_oplib::select_build! {
    browser {
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub struct PlanTemplate(std::rc::Rc<TemplateDef>);

        impl std::ops::Deref for PlanTemplate {
            type Target = TemplateDef;
            fn deref(&self) -> &TemplateDef {
                &self.0
            }
        }

        impl std::ops::DerefMut for PlanTemplate {
            fn deref_mut(&mut self) -> &mut TemplateDef {
                std::rc::Rc::make_mut(&mut self.0)
            }
        }

        impl From<TemplateDef> for PlanTemplate {
            fn from(template: TemplateDef) -> Self {
                Self(std::rc::Rc::new(template))
            }
        }

        impl Wire for PlanTemplate {
            fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
                TemplateDef::read(reader).map(Self::from)
            }

            fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
                self.0.write(writer)
            }
        }
    }
    full {
        pub type PlanTemplate = TemplateDef;
    }
}

tagged! {
    TemplateNode {
        0 => Element { tag: Text, attributes: PlanTable<Text, Attribute>,
                       children: Vec<TemplateNode>, events: PlanTable<Text, EventBinding> },
        1 => Text { value: Text },
        2 => Hole { hole: HoleId },
        3 => Region { selector: HoleId, arms: PlanMap<u32, TemplateId>,
                      default: Option<TemplateId> },
        4 => List { view: ViewId, window: Window, item: TemplateId, key: ElementIdentity },
        5 => Application { sub_plan: SubPlanUseId, bindings: PlanTable<InputId, Binding> },
        6 => Fragment { children: Vec<TemplateNode> },
        7 => Component { component: Text, properties: PlanTable<Text, Attribute>,
                         events: PlanTable<Text, EventBinding>, children: Vec<TemplateNode> },
        9 => Guest { frame: Box<GuestFrame>, events: PlanTable<Text, EventBinding> },
        8 => MemberView { member: HoleId, interface: InterfaceId, view: ViewId },
    }
}

impl TemplateNode {
    /// Lists the applications and member slots of this template in drawing order.
    pub fn sites(&self) -> Vec<&TemplateNode> {
        let mut pending = vec![self];
        let mut result = vec![];
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => pending.extend(children.iter().rev()),
                TemplateNode::Application { .. } | TemplateNode::MemberView { .. } => {
                    result.push(node)
                }
                _ => {}
            }
        }
        result
    }

    /// Whether this template gives a stored file to a guest. The guest asks for
    /// the file by its place in the view.
    pub fn gives_files(&self) -> bool {
        fn holds_file(shape: &ValueShape) -> bool {
            shape.kind.index_key() == b"blob" || shape.fields.iter().any(holds_file)
        }
        match self {
            Self::Fragment { children }
            | Self::Element { children, .. }
            | Self::Component { children, .. } => children.iter().any(Self::gives_files),
            Self::Guest { frame, .. } => frame.bindings.iter().any(|b| holds_file(&b.shape)),
            _ => false,
        }
    }

    /// Collects the holes in the rendered text and property sinks of this
    /// template only.
    pub fn shown_holes(&self) -> PlanKeys<HoleId> {
        let mut holes = Vec::new();
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            match node {
                Self::Hole { hole } => holes.push(*hole),
                // A byline shows only the author of the bound value.
                Self::Component {
                    component,
                    properties,
                    children,
                    ..
                } if component.index_key() == b"cf-author" => {
                    holes.extend(
                        properties
                            .iter()
                            .filter(|(name, _)| name.index_key() != b"value")
                            .filter_map(|(_, attr)| attr.hole()),
                    );
                    pending.extend(children);
                }
                Self::Element {
                    attributes,
                    children,
                    ..
                }
                | Self::Component {
                    properties: attributes,
                    children,
                    ..
                } => {
                    holes.extend(attributes.values().filter_map(Attribute::hole));
                    pending.extend(children);
                }
                Self::Fragment { children } => pending.extend(children),
                _ => {}
            }
        }
        holes.into_iter().collect()
    }

    /// Reports whether the browser uses native property rules for this node.
    pub fn uses_native_properties(&self) -> bool {
        match self {
            Self::Element { .. } => true,
            Self::Component { component, .. } => !component.index_key().contains(&b'-'),
            _ => false,
        }
    }
}

tagged! {
    /// The source of an attribute or component property. `Named` is a hole whose
    /// value holds records or cases, with the names a component reads them by.
    Attribute {
        0 => Constant { value: ConstantId },
        1 => Hole { hole: HoleId },
        2 => Named { hole: HoleId, shape: Box<ValueShape> },
    }
}

impl Attribute {
    /// Returns the hole that supplies the value, or `None` for a constant.
    pub fn hole(&self) -> Option<HoleId> {
        match self {
            Self::Constant { .. } => None,
            Self::Hole { hole } | Self::Named { hole, .. } => Some(*hole),
        }
    }
}

record! {
    Hole {
        field: FieldId,
        ty: TypeId,
        sink: SinkClass,
    }
}

tagged! {
    SinkClass {
        0 => Text,
        1 => Attribute,
        2 => Url,
        3 => Style,
        4 => Trusted { policy: PolicyId },
        5 => ComponentProperty { property: Text },
        6 => BlobSource,
        7 => InsideLink,
        8 => OutsideLink,
        9 => Title,
    }
}

record! {
    EventBinding {
        target: EventBindingTarget,
        argument_row_type: TypeId,
        arguments: PlanTable<FieldId, EventArgument>,
        lookups: Vec<EventLookup>,
        session_reads: PlanKeys<FieldUse>,
        prediction: Prediction,
    }
}

tagged! {
    /// The destination of a gesture. Reference bindings are resolved in the template's context.
    EventBindingTarget {
        0 => Handler { handler: HandlerId },
        1 => VerbRef { reference: Binding },
        2 => FieldRef { reference: Binding },
        3 => Reviewed { handler: HandlerId, node: u32, discloses: PlanKeys<HoleId> },
    }
}

tagged! {
    EventArgument {
        0 => Column { field: FieldId },
        1 => Compute { function: FunctionId },
        2 => Handle { name: Text },
        3 => Constant { value: ConstantId },
        4 => Payload { name: Text },
        5 => GuestRow { name: Text, collection: FieldId },
    }
}

record! {
    EventLookup {
        query: QueryId,
        parameters: PlanTable<ParameterId, EventArgument>,
    }
}

tagged! {
    Prediction {
        0 => ConfirmedOnly,
        1 => Predict { holes: PlanKeys<HoleId> },
        2 => SessionLocal,
    }
}

/// The components that show the words of their children and add none.
const SHOWS_CHILDREN: &[&str] = &[
    "cf-badge",
    "cf-button",
    "cf-heading",
    "cf-hstack",
    "cf-text",
    "cf-vstack",
];

/// Whether a template fixes every word that the component shows.
fn shows_children(component: &Text) -> bool {
    let mut names = SHOWS_CHILDREN.iter();
    names.any(|name| component.index_key() == name.as_bytes())
}

/// A reviewed event with the attributes of its control and of the nearest
/// surface around it in the same template.
#[derive(Clone, Copy)]
pub struct ReviewedSite<'a> {
    pub event: &'a EventBinding,
    /// The control, where it is a component and not an HTML element.
    component: Option<&'a Text>,
    control: &'a PlanTable<Text, Attribute>,
    children: &'a [TemplateNode],
    surface: Option<&'a PlanTable<Text, Attribute>>,
}

impl ReviewedSite<'_> {
    /// The whole text that the control shows, with each disclosed value in its
    /// place. There is none if the control shows words beside something that the
    /// template or the press does not state. A control without words has the
    /// name of its action instead.
    pub fn words(
        &self,
        constants: &[Constant],
        disclosed: &dyn Fn(HoleId) -> Option<String>,
    ) -> Option<String> {
        let mut text = String::new();
        let mut worded = false;
        let mut whole = self.component.is_none_or(shows_children);
        // A component shows the content of a slot only if it has this slot.
        let placed =
            |attributes: &PlanTable<Text, Attribute>| attributes.contains_key(&Text::from("slot"));
        let mut pending: Vec<_> = self.children.iter().rev().collect();
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::Text { value } => {
                    let part = String::from_utf16_lossy(&value.to_utf16());
                    worded |= part
                        .chars()
                        .any(|c| !commonfabric_core_oplib::text::is_whitespace(c as u32));
                    text.push_str(&part);
                }
                TemplateNode::Hole { hole } => match disclosed(*hole) {
                    Some(value) => text.push_str(&value),
                    None => whole = false,
                },
                TemplateNode::Fragment { children } => pending.extend(children.iter().rev()),
                TemplateNode::Element {
                    attributes,
                    children,
                    ..
                } => {
                    whole &= !placed(attributes);
                    pending.extend(children.iter().rev());
                }
                TemplateNode::Component {
                    component,
                    properties,
                    children,
                    ..
                } => {
                    whole &= shows_children(component) && !placed(properties);
                    pending.extend(children.iter().rev());
                }
                _ => whole = false,
            }
        }
        if !worded {
            return self.contract(constants).map(|contract| contract.action);
        }
        whole.then_some(text)
    }

    /// Resolves the declaration on the control and its surface. The signed
    /// plan fixes the values of the constant IDs.
    pub fn contract(&self, constants: &[Constant]) -> Option<UiContract> {
        let text = |attributes: &PlanTable<Text, Attribute>, name: &str| {
            let Attribute::Constant { value } = attributes.get(&Text::from(name))? else {
                return None;
            };
            let Constant::Value {
                value: Literal::String { value },
                ..
            } = constants.get(value.0 as usize)?
            else {
                return None;
            };
            let text = String::from_utf16(&value.to_utf16()).ok()?;
            (!text.trim().is_empty()).then_some(text)
        };
        let surface = self.surface?;
        Some(UiContract {
            action: text(self.control, "data-ui-action")?,
            trusted_pattern: text(surface, "data-ui-pattern")?,
            required_event_integrity: text(surface, "data-ui-event-integrity")?
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        })
    }
}

impl TemplateDef {
    /// Whether this template participates in gesture routing by hash.
    pub fn has_reviewed_event(&self) -> bool {
        self.reviewed_site(&mut |_, _| true).is_some()
    }

    /// Returns the event at a reviewed action of this template.
    pub fn reviewed(&self, node: u32) -> Option<&EventBinding> {
        self.reviewed_site(&mut |id, _| id == node)
            .map(|site| site.event)
    }

    /// Returns the event at a reviewed action with its declared contract.
    pub fn reviewed_action(
        &self,
        node: u32,
        constants: &[Constant],
    ) -> Option<(&EventBinding, UiContract)> {
        let site = self.reviewed_site(&mut |id, _| id == node)?;
        Some((site.event, site.contract(constants)?))
    }

    /// Returns the whole text of a reviewed control. See [`ReviewedSite::words`].
    pub fn reviewed_words(
        &self,
        node: u32,
        constants: &[Constant],
        disclosed: &dyn Fn(HoleId) -> Option<String>,
    ) -> Option<String> {
        self.reviewed_site(&mut |id, _| id == node)?
            .words(constants, disclosed)
    }

    /// Lists the reviewed events by node. A valid template numbers each one
    /// differently.
    pub fn reviewed_sites(&self) -> PlanTable<u32, ReviewedSite<'_>> {
        let mut sites = Vec::new();
        self.reviewed_site(&mut |node, site| {
            sites.push((node, site));
            false
        });
        sites.into_iter().collect()
    }

    /// Visits the reviewed events until the test accepts one.
    fn reviewed_site<'a>(
        &'a self,
        accepts: &mut dyn FnMut(u32, ReviewedSite<'a>) -> bool,
    ) -> Option<ReviewedSite<'a>> {
        let mut pending = vec![(&self.root, None)];
        while let Some((item, mut surface)) = pending.pop() {
            match item {
                TemplateNode::Element {
                    events,
                    children,
                    attributes: control,
                    ..
                }
                | TemplateNode::Component {
                    events,
                    children,
                    properties: control,
                    ..
                } => {
                    if control.contains_key(&Text::from("data-ui-pattern")) {
                        surface = Some(control);
                    }
                    let component = match item {
                        TemplateNode::Component { component, .. } => Some(component),
                        _ => None,
                    };
                    for event in events.values() {
                        let site = ReviewedSite {
                            event,
                            component,
                            control,
                            children,
                            surface,
                        };
                        if let EventBindingTarget::Reviewed { node, .. } = event.target
                            && accepts(node, site)
                        {
                            return Some(site);
                        }
                    }
                    pending.extend(children.iter().map(|child| (child, surface)));
                }
                TemplateNode::Fragment { children } => {
                    pending.extend(children.iter().map(|child| (child, surface)))
                }
                _ => {}
            }
        }
        None
    }
}

record! {
    GuestFrame {
        version: u32,
        document: GuestFile,
        script: GuestFile,
        assets: Vec<GuestFile>,
        grants: Vec<Text>,
        bindings: Vec<GuestBinding>,
    }
}

record! {
    GuestFile {
        specifier: Text,
        path: Text,
        hash: [u8; 32],
        size: u32,
        media_type: Text,
    }
}

record! {
    GuestBinding {
        kind: Text,
        name: Text,
        hole: Option<HoleId>,
        ty: TypeId,
        shape: ValueShape,
    }
}

// Each record slot carries its authored name. The verifier matches each
// position and primitive against the plan type before registration.
record! {
    ValueShape {
        name: Text,
        kind: Text,
        fields: Vec<ValueShape>,
    }
}

pub fn guest_media_type(path: &[u8]) -> &'static str {
    match path.rsplit(|b| *b == b'.').next().unwrap_or_default() {
        b"html" | b"htm" => "text/html",
        b"js" | b"mjs" => "text/javascript",
        b"css" => "text/css",
        b"svg" => "image/svg+xml",
        b"json" => "application/json",
        b"wasm" => "application/wasm",
        b"png" => "image/png",
        b"jpg" | b"jpeg" => "image/jpeg",
        b"webp" => "image/webp",
        b"gif" => "image/gif",
        b"woff" => "font/woff",
        b"woff2" => "font/woff2",
        b"mp3" => "audio/mpeg",
        b"wav" => "audio/wav",
        b"mp4" => "video/mp4",
        b"txt" => "text/plain",
        _ => "application/octet-stream",
    }
}
