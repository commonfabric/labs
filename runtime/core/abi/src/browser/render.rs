//! Binary representation of the renderer's template and change IR.

use commonfabric_core_exec::{
    Datum,
    render::{Change, InstanceRef, ListRef, Parent, Registration, RenderBatch},
};
use commonfabric_core_ir::{identity::Id, plan::*};

use super::{Reader, Writer, output_value};
use crate::{Error, Result};

pub(super) fn read_instance(read: &mut Reader<'_>, depth: usize) -> Result<InstanceRef> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    match read.byte()? {
        0 => Ok(InstanceRef::Explicit(read.u32()?)),
        1 => Ok(InstanceRef::Region(
            Box::new(read_instance(read, depth + 1)?),
            read.u32()?,
        )),
        _ => Err(Error::Encoding),
    }
}

fn instance(write: &mut Writer, instance: &InstanceRef) -> Result<()> {
    match instance {
        InstanceRef::Explicit(id) => {
            write.byte(0)?;
            write.u32(*id)
        }
        InstanceRef::Region(parent, region) => {
            write.byte(1)?;
            self::instance(write, parent)?;
            write.u32(*region)
        }
    }
}

fn list_ref(write: &mut Writer, list: &ListRef) -> Result<()> {
    instance(write, &list.instance)?;
    write.u32(list.list)
}

fn optional_id(write: &mut Writer, id: &Option<Id>) -> Result<()> {
    write.byte(u8::from(id.is_some()))?;
    if let Some(id) = id {
        write.bytes(id.as_bytes())?;
    }
    Ok(())
}

fn optional_number(write: &mut Writer, id: Option<u32>) -> Result<()> {
    write.byte(u8::from(id.is_some()))?;
    if let Some(id) = id {
        write.u32(id)?;
    }
    Ok(())
}

pub(super) fn batch(
    write: &mut Writer,
    batch: &commonfabric_core_exec::client::BrowserBatch,
) -> Result<()> {
    commands(write, batch, &batch.children)
}

pub(super) fn plain(write: &mut Writer, batch: &RenderBatch) -> Result<()> {
    commands(write, batch, &[])
}

use commonfabric_core_exec::render::Command;

/// The first byte of each command. `browser-codec.ts` reads the same numbers,
/// and the compiler refuses a number that is used twice.
#[repr(u8)]
enum Tag {
    Mount = 0,
    Unmount = 1,
    SetHole = 2,
    SetRegion = 3,
    ListInsert = 4,
    ListMove = 5,
    ListRemove = 6,
    Rekey = 7,
    Refused = 8,
    Minimum = 9,
    Threw = 11,
    Outdated = 12,
    Baseline = 13,
    ListReason = 14,
    TextLost = 15,
    ViewRefused = 16,
    Ended = 17,
    Unreturned = 18,
    Restated = 19,
}

pub(super) fn commands(
    write: &mut Writer,
    batch: &RenderBatch,
    children: &[Command],
) -> Result<()> {
    super::count(write, batch.templates.len())?;
    for template in &batch.templates {
        registration(write, template)?;
    }
    super::count(write, batch.changes.len() + children.len())?;
    for change in &batch.changes {
        self::change(write, change)?;
    }
    for command in children {
        match command {
            Command::Render(c) => change(write, c)?,
            Command::MountSlot {
                instance: id,
                plan,
                template,
                parent,
                step,
                ..
            } => {
                write.byte(Tag::Mount as u8)?;
                write.u32(*id)?;
                write.bytes(&plan.0)?;
                write.u32(template.0)?;
                write.byte(if step.is_some() { 3 } else { 2 })?;
                instance(write, &parent.instance)?;
                write.u32(parent.slot)?;
                if let Some(step) = step {
                    write.u32(step.template.0)?;
                    write.bytes(step.row.as_bytes())?;
                }
            }
            Command::Minimum { parent, text } => {
                write.byte(Tag::Minimum as u8)?;
                instance(write, &parent.instance)?;
                write.u32(parent.slot)?;
                write.byte(u8::from(text.is_some()))?;
                if let Some(datum) = text {
                    let commonfabric_core_exec::Value::Text(value) = &*datum.value else {
                        return Err(Error::Encoding);
                    };
                    write.text(&value.to_utf16())?;
                }
            }
        }
    }
    Ok(())
}

fn change(write: &mut Writer, change: &Change) -> Result<()> {
    match change {
        Change::Mount {
            instance,
            plan,
            template,
            parent,
        } => {
            write.byte(Tag::Mount as u8)?;
            write.u32(*instance)?;
            write.bytes(&plan.0)?;
            write.u32(template.0)?;
            match parent {
                Parent::Root(subscription) => {
                    write.byte(0)?;
                    write.u32(*subscription)
                }
                Parent::ListItem(list) => {
                    write.byte(1)?;
                    list_ref(write, list)
                }
            }
        }
        Change::Unmount { instance: target } => {
            write.byte(Tag::Unmount as u8)?;
            instance(write, target)
        }
        Change::SetHole {
            instance: target,
            hole,
            value,
        } => {
            write.byte(Tag::SetHole as u8)?;
            instance(write, target)?;
            write.u32(hole.0)?;
            output_value(write, &value.value, 0)
        }
        Change::SetRegion {
            instance: target,
            region,
            arm,
        } => {
            write.byte(Tag::SetRegion as u8)?;
            instance(write, target)?;
            write.u32(*region)?;
            optional_number(write, *arm)
        }
        Change::ListInsert {
            list,
            key,
            before,
            item,
        } => {
            write.byte(Tag::ListInsert as u8)?;
            list_ref(write, list)?;
            write.bytes(key.as_bytes())?;
            optional_id(write, before)?;
            write.u32(*item)
        }
        Change::ListMove { list, key, before } => {
            write.byte(Tag::ListMove as u8)?;
            list_ref(write, list)?;
            write.bytes(key.as_bytes())?;
            optional_id(write, before)
        }
        Change::ListRemove { list, key } => {
            write.byte(Tag::ListRemove as u8)?;
            list_ref(write, list)?;
            write.bytes(key.as_bytes())
        }
        Change::Rekey { list, from, to } => {
            write.byte(Tag::Rekey as u8)?;
            list_ref(write, list)?;
            write.bytes(from.as_bytes())?;
            write.bytes(to.as_bytes())
        }
        Change::ListReason { list, reason } => {
            write.byte(Tag::ListReason as u8)?;
            list_ref(write, list)?;
            super::optional_reason(write, *reason)
        }
        Change::Refused { event, reason } => {
            write.byte(Tag::Refused as u8)?;
            write.byte(u8::from(event.is_some()))?;
            if let Some(event) = event {
                super::blob_out(write, event)?;
            }
            super::outcome::write_reason(write, reason)
        }
        Change::Ended { subscription } => {
            write.byte(Tag::Ended as u8)?;
            write.u32(*subscription)
        }
        Change::Restated { event } => {
            write.byte(Tag::Restated as u8)?;
            super::blob_out(write, &super::event_message(event)?)
        }
        Change::Unreturned { event } => {
            write.byte(Tag::Unreturned as u8)?;
            super::blob_out(write, event)
        }
        Change::Threw { text } => {
            write.byte(Tag::Threw as u8)?;
            write.text(&text.to_utf16())
        }
        Change::Outdated => write.byte(Tag::Outdated as u8),
        Change::Baseline => write.byte(Tag::Baseline as u8),
        Change::TextLost => write.byte(Tag::TextLost as u8),
        Change::ViewRefused { subscription } => {
            write.byte(Tag::ViewRefused as u8)?;
            write.u32(*subscription)
        }
    }
}

fn registration(write: &mut Writer, registration: &Registration) -> Result<()> {
    write.bytes(&registration.plan.0)?;
    write.u32(registration.id.0)?;
    write.u32(registration.definition.view.0)?;
    let hash = template_hash(&registration.definition).map_err(|_| Error::Encoding)?;
    let mut windows = registration.list_windows.iter();
    node(write, &registration.definition.root, &hash, &mut windows)?;
    if windows.next().is_some() {
        return Err(Error::Encoding);
    }
    super::count(write, registration.definition.holes.len())?;
    for (id, hole) in &registration.definition.holes {
        write.u32(id.0)?;
        write.u32(hole.field.0)?;
        write.u32(hole.ty.0)?;
        match &hole.sink {
            SinkClass::Text => write.byte(0)?,
            SinkClass::Attribute => write.byte(1)?,
            SinkClass::Url => write.byte(2)?,
            SinkClass::BlobSource => write.byte(6)?,
            SinkClass::InsideLink => write.byte(7)?,
            SinkClass::OutsideLink => write.byte(8)?,
            SinkClass::Title => write.byte(9)?,
            SinkClass::Style => write.byte(3)?,
            SinkClass::Trusted { policy } => {
                write.byte(4)?;
                write.u32(policy.0)?;
            }
            SinkClass::ComponentProperty { property } => {
                write.byte(5)?;
                write.text(&property.to_utf16())?;
            }
        }
    }
    super::count(write, registration.constants.len())?;
    let labels = commonfabric_core_kernel::LabelDictionary::new();
    let label = labels.public();
    for (id, value) in &registration.constants {
        write.u32(id.0)?;
        let value = constant(value, &label)?;
        output_value(write, &value.value, 0)?;
    }
    super::count(write, registration.cases.len())?;
    for (hole, tag, name) in &registration.cases {
        write.u32(hole.0)?;
        write.u32(*tag)?;
        write.text(&name.to_utf16())?;
    }
    Ok(())
}

fn node(
    write: &mut Writer,
    node: &TemplateNode,
    hash: &[u8; 32],
    windows: &mut std::slice::Iter<'_, u32>,
) -> Result<()> {
    match node {
        TemplateNode::Element {
            tag,
            attributes,
            children,
            events,
        }
        | TemplateNode::Component {
            component: tag,
            properties: attributes,
            children,
            events,
        } => {
            write.byte(if matches!(node, TemplateNode::Element { .. }) {
                0
            } else {
                7
            })?;
            write.text(&tag.to_utf16())?;
            super::count(write, attributes.len())?;
            for (name, attr) in attributes {
                write.text(&name.to_utf16())?;
                match attr {
                    Attribute::Constant { value } => {
                        write.byte(0)?;
                        write.u32(value.0)?;
                    }
                    Attribute::Hole { hole } => {
                        write.byte(1)?;
                        write.u32(hole.0)?;
                    }
                    Attribute::Named { hole, shape } => {
                        write.byte(2)?;
                        write.u32(hole.0)?;
                        value_shape(write, shape)?;
                    }
                }
            }
            super::count(write, events.len())?;
            for (name, binding) in events {
                write.text(&name.to_utf16())?;
                event(write, binding, hash)?;
            }
            child_nodes(write, children, hash, windows)
        }
        TemplateNode::Guest { frame, events } => {
            write.byte(9)?;
            write.u32(frame.version)?;
            for file in [&frame.document, &frame.script] {
                guest_file(write, file)?;
            }
            super::count(write, frame.assets.len())?;
            for file in &frame.assets {
                guest_file(write, file)?;
            }
            super::count(write, frame.grants.len())?;
            for grant in &frame.grants {
                write.text(&grant.to_utf16())?;
            }
            super::count(write, frame.bindings.len())?;
            for b in &frame.bindings {
                write.text(&b.kind.to_utf16())?;
                write.text(&b.name.to_utf16())?;
                optional_number(write, b.hole.map(|h| h.0))?;
                value_shape(write, &b.shape)?;
            }
            super::count(write, events.len())?;
            for (name, binding) in events {
                write.text(&name.to_utf16())?;
                event(write, binding, hash)?;
            }
            Ok(())
        }
        TemplateNode::Text { value } => {
            write.byte(1)?;
            write.text(&value.to_utf16())
        }
        TemplateNode::Hole { hole } => {
            write.byte(2)?;
            write.u32(hole.0)
        }
        TemplateNode::Region {
            selector,
            arms,
            default,
        } => {
            write.byte(3)?;
            write.u32(selector.0)?;
            super::count(write, arms.len())?;
            for (tag, arm) in arms {
                write.u32(*tag)?;
                write.u32(arm.0)?;
            }
            optional_number(write, default.map(|id| id.0))
        }
        TemplateNode::List { view, item, .. } => {
            // A distinct tag keeps decoders without window IDs from misreading the next node.
            write.byte(10)?;
            write.u32(view.0)?;
            write.u32(item.0)?;
            write.u32(*windows.next().ok_or(Error::Encoding)?)
        }
        TemplateNode::Application { sub_plan, .. } => {
            write.byte(5)?;
            write.u32(sub_plan.0)
        }
        TemplateNode::Fragment { children } => {
            write.byte(6)?;
            child_nodes(write, children, hash, windows)
        }
        TemplateNode::MemberView {
            member,
            interface,
            view,
        } => {
            write.byte(8)?;
            write.u32(member.0)?;
            write.u32(interface.0)?;
            write.u32(view.0)
        }
    }
}

fn guest_file(write: &mut Writer, file: &GuestFile) -> Result<()> {
    write.text(&file.specifier.to_utf16())?;
    write.text(&file.path.to_utf16())?;
    write.bytes(&file.hash)?;
    write.u32(file.size)?;
    write.text(&file.media_type.to_utf16())
}

fn value_shape(write: &mut Writer, shape: &ValueShape) -> Result<()> {
    write.text(&shape.name.to_utf16())?;
    write.text(&shape.kind.to_utf16())?;
    super::count(write, shape.fields.len())?;
    for field in &shape.fields {
        value_shape(write, field)?;
    }
    Ok(())
}

fn child_nodes(
    write: &mut Writer,
    children: &[TemplateNode],
    hash: &[u8; 32],
    windows: &mut std::slice::Iter<'_, u32>,
) -> Result<()> {
    super::count(write, children.len())?;
    for child in children {
        node(write, child, hash, windows)?;
    }
    Ok(())
}

fn event(write: &mut Writer, binding: &EventBinding, hash: &[u8; 32]) -> Result<()> {
    match binding.target {
        EventBindingTarget::Handler { handler } => {
            write.byte(0)?;
            write.u32(handler.0)?;
        }
        EventBindingTarget::Reviewed {
            handler,
            node,
            ref discloses,
        } => {
            write.byte(3)?;
            write.u32(handler.0)?;
            write.u32(node)?;
            write.bytes(hash)?;
            super::count(write, discloses.len())?;
            for id in discloses {
                write.u32(id.0)?;
            }
        }
        EventBindingTarget::VerbRef { .. } => write.byte(1)?,
        EventBindingTarget::FieldRef { .. } => write.byte(2)?,
    }
    write.u32(binding.argument_row_type.0)?;
    arguments(write, binding.arguments.iter().map(|(id, arg)| (id.0, arg)))?;
    super::count(write, binding.lookups.len())?;
    for lookup in &binding.lookups {
        write.u32(lookup.query.0)?;
        arguments(write, lookup.parameters.iter().map(|(id, arg)| (id.0, arg)))?;
    }
    super::count(write, binding.session_reads.len())?;
    for field in &binding.session_reads {
        write.u32(field.relation.0)?;
        write.u32(field.field.0)?;
    }
    match &binding.prediction {
        Prediction::ConfirmedOnly => write.byte(0),
        Prediction::Predict { holes } => {
            write.byte(1)?;
            super::count(write, holes.len())?;
            for hole in holes {
                write.u32(hole.0)?;
            }
            Ok(())
        }
        Prediction::SessionLocal => write.byte(2),
    }
}

fn constant(value: &Literal, label: &commonfabric_core_kernel::TimedLabel) -> Result<Datum> {
    Ok(commonfabric_core_exec::eval::constant_datum(value, label))
}

fn arguments<'a>(
    write: &mut Writer,
    args: impl ExactSizeIterator<Item = (u32, &'a EventArgument)>,
) -> Result<()> {
    super::count(write, args.len())?;
    for (field, arg) in args {
        write.u32(field)?;
        match arg {
            EventArgument::Column { field } => {
                write.byte(0)?;
                write.u32(field.0)?;
            }
            EventArgument::Compute { function } => {
                write.byte(1)?;
                write.u32(function.0)?;
            }
            EventArgument::Handle { name } | EventArgument::GuestRow { name, .. } => {
                write.byte(2)?;
                write.text(&name.to_utf16())?;
            }
            EventArgument::Constant { value } => {
                write.byte(3)?;
                write.u32(value.0)?;
            }
            EventArgument::Payload { name } => {
                write.byte(4)?;
                write.text(&name.to_utf16())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handler_message_follows_its_command_tag() {
        let text = Text::from("Pick a day");
        let mut output = Writer::payload();
        change(&mut output, &Change::Threw { text: text.clone() }).unwrap();

        let mut expected = Writer::payload();
        expected.byte(11).unwrap();
        expected.text(&text.to_utf16()).unwrap();
        assert_eq!(output.finish(), expected.finish());
    }

    #[test]
    fn an_unreturned_answer_names_the_event_that_lost_it() {
        let event = vec![2, 7, 3];
        let mut output = Writer::payload();
        change(&mut output, &Change::Unreturned { event }).unwrap();

        let mut expected = Writer::payload();
        expected.byte(18).unwrap();
        expected.u32(3).unwrap();
        expected.bytes(&[2, 7, 3]).unwrap();
        assert_eq!(output.finish(), expected.finish());
    }

    #[test]
    fn the_reason_of_a_list_follows_its_place() {
        for (reason, bytes) in [
            (None, [0].as_slice()),
            (Some(UnavailableReason::Syncing), &[1, 1]),
            (Some(UnavailableReason::Error), &[1, 3]),
        ] {
            let list = ListRef {
                instance: InstanceRef::Explicit(7),
                list: 2,
            };
            let mut output = Writer::payload();
            change(&mut output, &Change::ListReason { list, reason }).unwrap();

            let mut expected = Writer::payload();
            expected.byte(14).unwrap();
            expected.byte(0).unwrap();
            expected.u32(7).unwrap();
            expected.u32(2).unwrap();
            expected.bytes(bytes).unwrap();
            assert_eq!(output.finish(), expected.finish());
        }
    }

    #[test]
    fn a_registration_carries_the_names_of_literal_cases() {
        let shape = |name: &str, kind: &str, fields| ValueShape {
            name: name.into(),
            kind: kind.into(),
            fields,
        };
        let colors = shape(
            "",
            "literal",
            vec![
                shape("green", "string", vec![]),
                shape("yellow", "string", vec![]),
            ],
        );
        let hole = |field, sink| Hole {
            field: FieldId(field),
            ty: TypeId(6),
            sink,
        };
        let property = SinkClass::ComponentProperty {
            property: "label".into(),
        };
        // The row client's build wraps a template so that plans can share it.
        #[allow(clippy::useless_conversion)]
        let definition: PlanTemplate = TemplateDef {
            view: ViewId(5),
            root: TemplateNode::Component {
                component: "cf-chip".into(),
                properties: [(
                    "label".into(),
                    Attribute::Named {
                        hole: HoleId(0),
                        shape: Box::new(colors),
                    },
                )]
                .into(),
                events: Default::default(),
                children: vec![TemplateNode::Hole { hole: HoleId(1) }],
            },
            holes: [
                (HoleId(0), hole(7, property)),
                (HoleId(1), hole(8, SinkClass::Text)),
            ]
            .into(),
        }
        .into();
        let batch = RenderBatch {
            templates: vec![Registration {
                plan: PlanHash([3; 32]),
                id: TemplateId(4),
                definition,
                list_windows: vec![],
                constants: Default::default(),
                cases: vec![
                    (HoleId(0), 0, "green".into()),
                    (HoleId(0), 1, "yellow".into()),
                    (HoleId(1), 1, "yellow".into()),
                ],
            }],
            changes: vec![],
        };
        let mut output = Writer::payload();
        plain(&mut output, &batch).unwrap();

        // The layout is the one that `browser-wire.md` gives.
        let mut expected = Writer::payload();
        let number = |w: &mut Writer, n: u32| w.u32(n).unwrap();
        let text = |w: &mut Writer, s: &str| w.text(&Text::from(s).to_utf16()).unwrap();
        let w = &mut expected;
        number(w, 1);
        w.bytes(&[3; 32]).unwrap();
        number(w, 4);
        number(w, 5);
        w.byte(7).unwrap();
        text(w, "cf-chip");
        number(w, 1);
        text(w, "label");
        w.byte(2).unwrap();
        number(w, 0);
        for (name, kind, children) in [
            ("", "literal", 2),
            ("green", "string", 0),
            ("yellow", "string", 0),
        ] {
            text(w, name);
            text(w, kind);
            number(w, children);
        }
        number(w, 0);
        number(w, 1);
        w.byte(2).unwrap();
        number(w, 1);
        number(w, 2);
        for n in [0, 7, 6] {
            number(w, n);
        }
        w.byte(5).unwrap();
        text(w, "label");
        for n in [1, 8, 6] {
            number(w, n);
        }
        w.byte(0).unwrap();
        number(w, 0);
        number(w, 3);
        for (hole, tag, name) in [(0, 0, "green"), (0, 1, "yellow"), (1, 1, "yellow")] {
            number(w, hole);
            number(w, tag);
            text(w, name);
        }
        number(w, 0);
        assert_eq!(output.finish(), expected.finish());
    }
}
