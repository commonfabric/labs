//! Checks transport-visible hole data before it enters rows or render commands.
use crate::{Datum, Refusal, Value, World};
use commonfabric_core_ir::plan::{HoleId, PlanKeys, SinkClass, TemplateNode};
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

/// What a shelf draws for a value that someone besides its viewer can read.
pub const NOT_PRIVATE: &str = "Not shown: this part isn't private.";

/// Whether a `cf-shelf` may show a value: the value's label, as stored,
/// names the viewer and nobody else. The check comes after the ordinary
/// sink check and never replaces it.
// RULING-PENDING(CLIENT-132)
pub fn fits_shelf(
    datum: &Datum,
    display: &Clearance,
    labels: &LabelDictionary,
) -> Result<bool, Refusal> {
    labels
        .fits_audience_id(display, &datum.label)
        .map_err(|_| Refusal::Refused)
}

/// What a shelf draws for a value its hole already admits: the value where
/// it fits, the shelf's own words under a public label where text does not,
/// and nothing for any other kind of hole. The second result says whether
/// the value itself is shown.
pub fn shelved(
    value: &Datum,
    text: bool,
    display: &Clearance,
    labels: &LabelDictionary,
) -> Result<(Option<Datum>, bool), Refusal> {
    if fits_shelf(value, display, labels)? {
        return Ok((Some(value.clone()), true));
    }
    let words = text.then(|| Datum::new(Value::Text(NOT_PRIVATE.into()), labels.public()));
    Ok((words, false))
}

/// Whether a hole holds the shelf's words in place of a value.
pub fn not_private(datum: &Datum) -> bool {
    matches!(&*datum.value, Value::Text(text) if text.index_key() == NOT_PRIVATE.as_bytes())
}

/// Whether a template node is the trusted shelf.
pub fn is_shelf(node: &TemplateNode) -> bool {
    matches!(node, TemplateNode::Component { component, .. } if component.index_key() == b"cf-shelf")
}

/// Every hole of a template that a shelf holds to its viewer: a text hole
/// drawn inside one, wherever else it is drawn, and a hole that selects a
/// branch inside one. Arms and list items are templates of their own, and
/// inherit the shelf they are drawn in.
pub fn shelf_holes(node: &TemplateNode) -> PlanKeys<HoleId> {
    fn walk(node: &TemplateNode, shelf: bool, held: &mut PlanKeys<HoleId>) {
        let shelf = shelf || is_shelf(node);
        match node {
            TemplateNode::Hole { hole } | TemplateNode::Region { selector: hole, .. } if shelf => {
                held.insert(*hole);
            }
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => {
                for child in children {
                    walk(child, shelf, held);
                }
            }
            _ => {}
        }
    }
    let mut held = PlanKeys::new();
    walk(node, false, &mut held);
    held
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
    // A failed value writes nothing, so it has no text to check. The place
    // can still learn that it failed, so the ceilings below apply.
    let failed = matches!(*datum.value, Value::Reason(_));
    let absent = failed || *datum.value == Value::Undefined;
    let ceiling = match sink {
        // Action names belong to the static template. Even a cleared viewer
        // cannot supply one through a property hole.
        SinkClass::ComponentProperty { property }
            if property
                .index_key()
                .get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data-ui-")) =>
        {
            return Ok(false);
        }
        SinkClass::BlobSource => {
            return Ok(absent
                || matches!(*datum.value, Value::Blob(_))
                || matches!(&*datum.value, Value::Some(inner) if matches!(*inner.value, Value::Blob(_))));
        }
        SinkClass::InsideLink
        | SinkClass::OutsideLink
        | SinkClass::Title
        | SinkClass::Text
        | SinkClass::Attribute => return Ok(true),
        SinkClass::Trusted { policy } => {
            let Some(ceiling) = world.policies.get(policy) else {
                return Ok(false);
            };
            if (string.is_none() && !failed)
                || !labels
                    .can_access_id(display, ceiling)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            if let Some(floor) = world.integrity.get(policy)
                && !failed
                && !labels
                    .satisfies_integrity_id(floor, &datum.label)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            ceiling.clone()
        }
        SinkClass::Url
            if absent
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
            if absent
                || string
                    .as_deref()
                    .is_some_and(commonfabric_core_verify::safe_style) =>
        {
            return Ok(true);
        }
        // Patterns can request an integrity check but cannot report its
        // result, inject a host label or grant a declassification.
        SinkClass::ComponentProperty { property }
            if [
                b"cfcLabel".as_slice(),
                b"textIntegrityState",
                b"authorshipState",
                b"declassifyConfidentiality",
                b"maxConfidentiality",
            ]
            .iter()
            .any(|name| property.index_key().eq_ignore_ascii_case(name)) =>
        {
            return Ok(false);
        }
        SinkClass::ComponentProperty { property }
            if !native && property.index_key() == b"requiredTextIntegrity" =>
        {
            let Value::Record(fields) = &*datum.value else {
                return Ok(false);
            };
            if fields.len() != 2
                || !matches!(fields.get(&0).map(|f| &*f.value), Some(Value::Text(kind)) if kind.index_key()==b"authored-by")
                || !matches!(fields.get(&1).map(|f| &*f.value), Some(Value::Text(subject) | Value::Principal(subject)) if !subject.index_key().is_empty() && String::from_utf16(&subject.to_utf16()).is_ok())
            {
                return Ok(false);
            }
            labels.public()
        }
        SinkClass::ComponentProperty { property }
            if !native
                && (property.index_key().eq_ignore_ascii_case(b"url")
                    || property.index_key().eq_ignore_ascii_case(b"avatar")) =>
        {
            if !absent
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
            ("data-ui-pattern", "Profile", false),
            ("data-ui-event-integrity", "Profile", false),
            ("url", "https://example.org/", true),
            ("url", "javascript:alert(1)", false),
            ("url", "//example.org", false),
            ("author", "alice", true),
            ("avatar", "https://example.org/alice", true),
            ("avatar", "javascript:alert(1)", false),
            ("avatar", "//example.org", false),
            ("cfcLabel", "verified", false),
            ("authorshipState", "verified", false),
            ("textIntegrityState", "ok", false),
            ("declassifyConfidentiality", "release", false),
            ("maxConfidentiality", "public", false),
            ("requiredTextIntegrity", "alice", false),
            ("terms", "terms", true),
            ("policy", "policy", true),
            ("output", "answer", true),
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

    #[test]
    fn a_failed_value_needs_no_valid_text_but_keeps_to_the_ceiling() {
        use commonfabric_core_ir::plan::UnavailableReason;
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
        let property = |name: &str| SinkClass::ComponentProperty {
            property: name.into(),
        };
        // An address and the property of a component can leave the page.
        for (sink, public, private) in [
            (SinkClass::Style, true, true),
            (SinkClass::BlobSource, true, true),
            (SinkClass::Url, true, false),
            (property("url"), true, false),
            (property("avatar"), true, false),
            // Without its claim the component could show any author's text.
            (property("requiredTextIntegrity"), false, false),
            (property("data-ui-action"), false, false),
        ] {
            for (label, allowed) in [(labels.public(), public), (secret.clone(), private)] {
                let failed = Datum::new(Value::Reason(UnavailableReason::Error), label);
                assert_eq!(
                    sink_allowed(
                        &sink,
                        false,
                        &failed,
                        &World::default(),
                        &display,
                        &mut labels
                    )
                    .unwrap(),
                    allowed,
                    "{sink:?}"
                );
            }
        }
    }

    #[test]
    fn a_cleared_reader_cannot_put_a_private_subject_in_an_authorship_claim() {
        let mut labels = LabelDictionary::new();
        let reader = Atom::User("alice".into());
        let display = Clearance::new(
            &make_principal(0, std::slice::from_ref(&reader)),
            &[],
            MemoPosition::default(),
        );
        let public = labels.public();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![reader]],
                ..Default::default()
            })
            .unwrap();
        for (kind, subject, label, allowed) in [
            ("authored-by", "alice", public.clone(), true),
            ("authored-by", "alice", private, false),
            ("authored-by", "", public.clone(), false),
            ("other", "alice", public.clone(), false),
        ] {
            let claim = Datum::new(
                Value::Record(
                    [
                        (0, Datum::new(Value::Text(kind.into()), public.clone())),
                        (1, Datum::new(Value::Principal(subject.into()), label)),
                    ]
                    .into(),
                ),
                public.clone(),
            );
            assert_eq!(
                sink_allowed(
                    &SinkClass::ComponentProperty {
                        property: "requiredTextIntegrity".into()
                    },
                    false,
                    &claim,
                    &World::default(),
                    &display,
                    &mut labels
                )
                .unwrap(),
                allowed
            );
        }
    }
}
