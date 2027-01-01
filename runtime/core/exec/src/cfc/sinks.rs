//! Checks transport-visible hole data before it enters rows or render commands.
use crate::{Datum, Refusal, Value, World};
use commonfabric_core_ir::plan::SinkClass;
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hasher};

/// A paint often repeats the same public styles. Keep four recently checked
/// texts per bucket so that a stream of new styles never moves a long list.
/// The hash only selects a bucket. A hit needs the entire declaration text.
#[derive(Default)]
struct SafeStyles(Vec<[String; 4]>);

impl SafeStyles {
    const GROUPS: usize = 512;
    // Short styles cost little to check. Limit the memory of longer ones.
    const BYTES: std::ops::RangeInclusive<usize> = 16..=512;

    fn group(text: &str) -> usize {
        let mut hash = DefaultHasher::new();
        hash.write(text.as_bytes());
        (hash.finish() as usize) % Self::GROUPS
    }

    fn accepts(&mut self, text: &str, check: impl FnOnce(&str) -> bool) -> bool {
        if !Self::BYTES.contains(&text.len()) {
            return check(text);
        }
        let at = Self::group(text);
        if self
            .0
            .get(at)
            .is_some_and(|group| group.iter().any(|kept| kept == text))
        {
            return true;
        }
        if !check(text) {
            return false;
        }
        if self.0.is_empty() {
            self.0.resize_with(Self::GROUPS, Default::default);
        }
        let group = &mut self.0[at];
        group.rotate_right(1);
        text.clone_into(&mut group[0]);
        true
    }
}

thread_local! {
    static SAFE_STYLES: RefCell<SafeStyles> = RefCell::default();
}

fn safe_public_style(text: &str) -> bool {
    SAFE_STYLES.with_borrow_mut(|safe| safe.accepts(text, commonfabric_core_verify::safe_style))
}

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
        // The stored bytes are UTF-8 unless a surrogate has no partner.
        Value::Text(s) => std::str::from_utf8(s.index_key()).ok(),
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
        SinkClass::Url if absent || string.is_some_and(commonfabric_core_verify::safe_url) => {
            if local {
                return Ok(true);
            }
            labels.public()
        }
        SinkClass::Style => {
            // One thread can serve several readers. Keep only public text
            // between paints. Every style passes the same grammar check.
            return Ok(absent
                || string.is_some_and(|text| {
                    if labels.is_public(&datum.label) {
                        safe_public_style(text)
                    } else {
                        commonfabric_core_verify::safe_style(text)
                    }
                }));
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
            if !native && property.index_key() == b"profile" =>
        {
            labels.public()
        }
        SinkClass::ComponentProperty { property }
            if commonfabric_core_verify::safe_property(property)
                && (!native || native_property_value(&datum.value)) =>
        {
            if local {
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
    fn an_accepted_style_is_checked_once() {
        let mut safe = SafeStyles::default();
        let mut checks = 0;
        let mut accepts = |safe: &mut SafeStyles, text: &str| {
            safe.accepts(text, |text| {
                checks += 1;
                commonfabric_core_verify::safe_style(text)
            })
        };
        assert!(accepts(&mut safe, "background-color: red"));
        assert!(accepts(&mut safe, "background-color: red"));
        // Each other text has its own check, also one that only differs in its
        // spaces or that starts with an accepted text.
        assert!(accepts(&mut safe, "background-color:red"));
        assert!(!accepts(
            &mut safe,
            "background-color: red; background: url(//x)"
        ));
        assert!(!accepts(
            &mut safe,
            "background-color: red; background: url(//x)"
        ));
        assert_eq!(checks, 4);
    }

    #[test]
    fn only_public_styles_are_kept_and_each_paint_checks_the_reader() {
        use commonfabric_core_oplib::text::Text;

        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let reader = Atom::User("reader".into());
        let clearance = |atom| {
            let principal = make_principal(0, std::slice::from_ref(&atom));
            Clearance::new(&principal, &[], MemoPosition::default(), None)
        };
        let display = clearance(reader.clone());
        let other = clearance(Atom::User("other".into()));
        let secret = labels
            .intern(Label {
                confidentiality: vec![vec![reader]],
                ..Default::default()
            })
            .unwrap();
        let world = World::default();
        let mut shown = |text, label, to: &Clearance| {
            let datum = Datum::new(Value::Text(text), label);
            sink_allowed(&SinkClass::Style, false, &datum, &world, to, &mut labels).unwrap()
        };
        SAFE_STYLES.with_borrow_mut(|safe| safe.0.clear());
        assert!(shown(
            "background-color: red".into(),
            secret.clone(),
            &display
        ));
        assert!(!shown(
            "background: url(//x)".into(),
            secret.clone(),
            &display
        ));
        SAFE_STYLES.with_borrow(|safe| assert!(safe.0.is_empty()));
        assert!(shown(
            "background-color: red".into(),
            public.clone(),
            &display
        ));
        SAFE_STYLES.with_borrow(|safe| assert!(!safe.0.is_empty()));
        assert!(!shown("background-color: red".into(), secret, &other));
        assert!(!shown(Text::from_utf16(&[0xd800]), public, &display));
    }

    #[test]
    fn accepted_styles_take_limited_memory() {
        let mut safe = SafeStyles::default();
        let long = "x".repeat(SafeStyles::BYTES.end() + 1);
        for text in ["color: red", &long] {
            assert!(safe.accepts(text, |_| true));
            assert!(!safe.accepts(text, |_| false));
        }
        assert!(safe.0.is_empty());

        // Five distinct texts in one bucket force its oldest entry out.
        let mut groups = vec![Vec::new(); SafeStyles::GROUPS];
        for n in 0..=SafeStyles::GROUPS * 4 {
            let text = format!("background-color: red; width: {n}px");
            let group = &mut groups[SafeStyles::group(&text)];
            group.push(text);
            if group.len() == 5 {
                break;
            }
        }
        let texts = groups.iter().find(|group| group.len() == 5).unwrap();
        for text in texts {
            assert!(safe.accepts(text, |_| true));
        }
        assert!(!safe.accepts(&texts[0], |_| false));
        for text in &texts[1..] {
            assert!(safe.accepts(text, |_| false));
        }
    }

    #[test]
    fn component_holes_cannot_supply_action_names_or_disclose_private_properties() {
        let mut labels = LabelDictionary::new();
        let reader = Atom::User("reader".into());
        let display = Clearance::new(
            &make_principal(0, std::slice::from_ref(&reader)),
            &[],
            MemoPosition::default(),
            None,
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
            ("author", "alice", true),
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

    /// The page draws a picture in Markdown as its `alt` text, so nothing leaves.
    #[test]
    fn private_markdown_with_a_picture_reaches_its_reader() {
        let mut labels = LabelDictionary::new();
        let reader = Atom::User("reader".into());
        let clearance = |atom| {
            let principal = make_principal(0, std::slice::from_ref(&atom));
            Clearance::new(&principal, &[], MemoPosition::default(), None)
        };
        let displays = [
            (clearance(reader.clone()), true),
            (clearance(Atom::User("other".into())), false),
        ];
        let secret = Label {
            confidentiality: vec![vec![reader]],
            ..Default::default()
        };
        let secret = labels.intern(secret).unwrap();
        let content = Value::Text("![map](https://example.org/a.png)".into());
        let content = Datum::new(content, secret);
        let sink = SinkClass::ComponentProperty {
            property: "content".into(),
        };
        let world = World::default();
        for (display, shown) in displays {
            let allowed = sink_at(&sink, false, true, &content, &world, &display, &mut labels);
            assert_eq!(allowed.unwrap(), shown);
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
            None,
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
            (property("message"), true, false),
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
            None,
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
