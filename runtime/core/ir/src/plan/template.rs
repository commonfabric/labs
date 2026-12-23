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
    /// Checks the rendered text and property sinks of this template only.
    pub fn shows(&self, id: HoleId) -> bool {
        match self {
            Self::Hole { hole } => *hole == id,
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
                attributes.values().any(|a| a.hole() == Some(id))
                    || children.iter().any(|child| child.shows(id))
            }
            Self::Fragment { children } => children.iter().any(|child| child.shows(id)),
            _ => false,
        }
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

type ReviewedSite<'a> = (
    &'a EventBinding,
    &'a PlanTable<Text, Attribute>,
    Option<&'a PlanTable<Text, Attribute>>,
);

impl TemplateDef {
    /// Whether this template participates in gesture routing by hash.
    pub fn has_reviewed_event(&self) -> bool {
        self.reviewed_site(None).is_some()
    }

    /// Returns the event at a reviewed action of this template.
    pub fn reviewed(&self, node: u32) -> Option<&EventBinding> {
        self.reviewed_site(Some(node)).map(|(event, _, _)| event)
    }

    /// Resolves the declaration on the control and its nearest surface in
    /// this template. The signed plan fixes the values of the constant IDs.
    pub fn reviewed_action(
        &self,
        node: u32,
        constants: &[Constant],
    ) -> Option<(&EventBinding, UiContract)> {
        let (event, control, surface) = self.reviewed_site(Some(node))?;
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
        let surface = surface?;
        let contract = UiContract {
            action: text(control, "data-ui-action")?,
            trusted_pattern: text(surface, "data-ui-pattern")?,
            required_event_integrity: text(surface, "data-ui-event-integrity")?
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        };
        Some((event, contract))
    }

    fn reviewed_site(&self, node: Option<u32>) -> Option<ReviewedSite<'_>> {
        let mut pending = vec![(&self.root, None)];
        while let Some((item, mut surface)) = pending.pop() {
            match item {
                TemplateNode::Element {
                    events,
                    children,
                    attributes,
                    ..
                }
                | TemplateNode::Component {
                    events,
                    children,
                    properties: attributes,
                    ..
                } => {
                    if attributes.contains_key(&Text::from("data-ui-pattern")) {
                        surface = Some(attributes);
                    }
                    if let Some(binding) = events.values().find(
                        |e| matches!(e.target,EventBindingTarget::Reviewed {node:n,..} if node.is_none_or(|id| id == n)),
                    ) {
                        return Some((binding, attributes, surface));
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
