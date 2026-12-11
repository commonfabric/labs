//! Declarative templates, typed holes, and event bindings.

use super::*;

identifiers!(u32; HoleId);

record! {
    TemplateDef {
        view: ViewId,
        root: TemplateNode,
        holes: BTreeMap<HoleId, Hole>,
    }
}

tagged! {
    TemplateNode {
        0 => Element { tag: Text, attributes: BTreeMap<Text, Attribute>,
                       children: Vec<TemplateNode>, events: BTreeMap<Text, EventBinding> },
        1 => Text { value: Text },
        2 => Hole { hole: HoleId },
        3 => Region { selector: HoleId, arms: BTreeMap<u32, TemplateId>,
                      default: Option<TemplateId> },
        4 => List { view: ViewId, window: Window, item: TemplateId, key: ElementIdentity },
        5 => Application { sub_plan: SubPlanUseId, bindings: BTreeMap<InputId, Binding> },
        6 => Fragment { children: Vec<TemplateNode> },
        7 => Component { component: Text, properties: BTreeMap<Text, Attribute>,
                         events: BTreeMap<Text, EventBinding>, children: Vec<TemplateNode> },
        8 => MemberView { member: HoleId, interface: InterfaceId, view: ViewId },
    }
}

tagged! {
    Attribute {
        0 => Constant { value: ConstantId },
        1 => Hole { hole: HoleId },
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
    }
}

record! {
    EventBinding {
        handler: HandlerId,
        argument_row_type: TypeId,
        arguments: BTreeMap<FieldId, EventArgument>,
        lookups: Vec<EventLookup>,
        session_reads: BTreeSet<FieldUse>,
        prediction: Prediction,
    }
}

tagged! {
    EventArgument {
        0 => Column { field: FieldId },
        1 => Compute { function: FunctionId },
        2 => Handle { name: Text },
        3 => Constant { value: ConstantId },
    }
}

record! {
    EventLookup {
        query: QueryId,
        parameters: BTreeMap<ParameterId, EventArgument>,
    }
}

tagged! {
    Prediction {
        0 => ConfirmedOnly,
        1 => Predict { holes: BTreeSet<HoleId> },
        2 => SessionLocal,
    }
}
