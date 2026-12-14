//! Checks transport-visible hole data before it enters rows or render commands.
use crate::{Datum, Refusal, Value, World};
use commonfabric_core_ir::plan::SinkClass;
use commonfabric_core_kernel::{Clearance, LabelDictionary};

/// Checks the display principal, destination ceiling, and grammar at a hole's targets.
pub fn sink_allowed(
    sink: &SinkClass,
    native: bool,
    datum: &Datum,
    world: &World,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, Refusal> {
    // The projection packer handles unbound custom editors before the
    // host checks scalar value properties without a template.
    let local = native
        && matches!(sink, SinkClass::ComponentProperty { property } if property.index_key() == b"value");
    sink_at(sink, native, local, datum, world, display, labels)
}

/// A URL or property needs every destination to be a reviewed local writer.
pub(crate) fn sink_at(
    sink: &SinkClass,
    native: bool,
    local: bool,
    datum: &Datum,
    world: &World,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, Refusal> {
    if !super::readable(datum, display, labels).map_err(|_| Refusal::Refused)? {
        return Ok(false);
    }
    let string = match &*datum.value {
        Value::Text(s) => String::from_utf16(&s.to_utf16()).ok(),
        _ => None,
    };
    let ceiling = match sink {
        // Action names belong to the static template. Even a cleared viewer
        // cannot supply one through a property hole.
        SinkClass::ComponentProperty { property }
            if property.index_key().eq_ignore_ascii_case(b"data-ui-action") =>
        {
            return Ok(false);
        }
        SinkClass::Text | SinkClass::Attribute => return Ok(true),
        SinkClass::Trusted { policy } => {
            let Some(ceiling) = world.policies.get(policy) else {
                return Ok(false);
            };
            if string.is_none()
                || !labels
                    .can_access_id(display, ceiling)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            if let Some(floor) = world.integrity.get(policy)
                && !labels
                    .satisfies_integrity_id(floor, &datum.label)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            ceiling.clone()
        }
        SinkClass::Url
            if *datum.value == Value::Undefined
                || string
                    .as_deref()
                    .is_some_and(commonfabric_core_verify::safe_url) =>
        {
            if local {
                return Ok(true);
            }
            labels.public()
        }
        SinkClass::Style
            if *datum.value == Value::Undefined
                || string.as_deref().is_some_and(super::css::safe_style) =>
        {
            return Ok(true);
        }
        SinkClass::ComponentProperty { property }
            if !native && property.index_key().eq_ignore_ascii_case(b"url") =>
        {
            if *datum.value != Value::Undefined
                && !string
                    .as_deref()
                    .is_some_and(commonfabric_core_verify::safe_preview_url)
            {
                return Ok(false);
            }
            labels.public()
        }
        SinkClass::ComponentProperty { property }
            if !native && property.index_key() == b"profile" =>
        {
            labels.public()
        }
        SinkClass::ComponentProperty { property }
            if commonfabric_core_verify::safe_property(property)
                && (!native || native_property_value(&datum.value)) =>
        {
            // Markdown image syntax can fetch a resource without a gesture.
            // Include reference images whose destination is defined elsewhere.
            if local
                && (property.index_key() != b"content"
                    || string.as_deref().is_some_and(|text| !text.contains("![")))
            {
                return Ok(true);
            }
            labels.public()
        }
        _ => return Ok(false),
    };
    fn fits(
        value: &Datum,
        ceiling: &commonfabric_core_kernel::TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<bool, Refusal> {
        if !labels
            .can_write_ids(&value.label, ceiling)
            .map_err(|_| Refusal::Refused)?
        {
            return Ok(false);
        }
        for child in value.children() {
            if !fits(child, ceiling, labels)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fits(datum, &ceiling, labels)
}

/// Matches the scalars produced by the browser codec for a native property.
fn native_property_value(mut value: &Value) -> bool {
    while let Value::Some(payload) = value {
        value = &payload.value;
    }
    matches!(
        value,
        Value::Undefined
            | Value::Null
            | Value::Bool(_)
            | Value::Int(_)
            | Value::Number(_)
            | Value::Text(_)
            | Value::Principal(_)
            | Value::Time(_)
            | Value::Date(_)
            | Value::Enum(_)
            | Value::Reason(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{Atom, Label, MemoPosition, make_principal};

    #[test]
    fn component_holes_cannot_supply_action_names_or_disclose_private_properties() {
        let mut labels = LabelDictionary::new();
        let reader = Atom::User("reader".into());
        let display = Clearance::new(
            &make_principal(0, std::slice::from_ref(&reader)),
            &[],
            MemoPosition::default(),
        );
        let secret = labels
            .intern(Label {
                confidentiality: vec![vec![reader]],
                ..Default::default()
            })
            .unwrap();
        let world = World::default();
        for (property, text, public) in [
            ("data-ui-action", "CreateProfile", false),
            ("DATA-UI-ACTION", "CreateProfile", false),
            ("url", "https://example.org/", true),
            ("url", "javascript:alert(1)", false),
            ("url", "//example.org", false),
            ("message", "Empty", true),
            ("placeholder", "Add", true),
            ("buttonText", "Upload", true),
        ] {
            let sink = SinkClass::ComponentProperty {
                property: property.into(),
            };
            let datum = Datum::new(Value::Text(text.into()), secret.clone());
            assert!(crate::cfc::readable(&datum, &display, &mut labels).unwrap());
            assert!(
                !sink_allowed(&sink, false, &datum, &world, &display, &mut labels).unwrap(),
                "{property}"
            );
            let datum = Datum::new(Value::Text(text.into()), labels.public());
            assert_eq!(
                sink_allowed(&sink, false, &datum, &world, &display, &mut labels).unwrap(),
                public,
                "{property}"
            );
        }
    }
}
