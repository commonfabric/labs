//! Component properties whose value can be private to the viewer.

/// Properties that only change what the viewer's own page shows. The entry `*`
/// holds for every component. The component does not load, open or send the
/// value, and no event returns it to the pattern.
///
/// An event can carry such a value in the browser, as the `cf-click` of a
/// `cf-list-item` carries its `label`. The compiler's `sent_data` and the
/// client's `EVENT_DATA` must not list it, because an event argument has no
/// confidentiality label.
///
/// `disabled` decides whether the viewer can cause an event, as it does on an
/// HTML element.
#[rustfmt::skip]
const DRAWN: &[(&str, &[&str])] = &[
    ("*", &["title"]),
    ("cf-avatar", &["alt", "name", "size"]),
    ("cf-badge", &["color", "size", "variant"]),
    ("cf-button", &["color", "disabled", "size", "variant"]),
    ("cf-cell-link", &["label"]),
    ("cf-checkbox", &["disabled", "indeterminate"]),
    ("cf-chip", &["color", "label", "size"]),
    ("cf-collapsible", &["disabled"]),
    ("cf-copy-button", &["disabled", "feedbackDuration", "iconOnly", "size", "variant"]),
    ("cf-heading", &["level", "noMargin"]),
    ("cf-hstack", &[
        "align", "gap", "justify", "padding", "pb", "pl", "pr", "pt", "px", "py", "reverse", "wrap",
    ]),
    ("cf-input", &["disabled", "error", "placeholder", "readonly", "size"]),
    ("cf-list-item", &["description", "disabled", "label"]),
    ("cf-markdown", &["compact", "streaming", "variant"]),
    ("cf-message-input", &["buttonText", "disabled", "placeholder", "size"]),
    ("cf-pattern-install", &["author", "destinationName", "disabled", "patternTitle"]),
    ("cf-profile-badge", &["fallbackName", "size"]),
    ("cf-select", &["disabled", "placeholder", "size"]),
    ("cf-submit-input", &["buttonText", "disabled", "placeholder"]),
    ("cf-text", &["block", "tone", "truncate", "variant"]),
    ("cf-textarea", &["disabled", "error", "placeholder", "readonly", "rows", "size"]),
    ("cf-vstack", &[
        "align", "gap", "justify", "padding", "pb", "pl", "pr", "pt", "px", "py", "reverse",
    ]),
];

/// The component and property names of values that only change what the
/// viewer's own page shows. The component `*` stands for every component.
pub fn drawn_properties() -> impl Iterator<Item = (&'static str, &'static str)> {
    let entries = DRAWN.iter();
    entries.flat_map(|&(tag, names)| names.iter().map(move |&name| (tag, name)))
}

/// Whether a component property takes a value that only the viewer may read.
/// Every other property takes public data only.
pub fn viewer_property(tag: &str, name: &str) -> bool {
    match (tag, name) {
        // CLIENT-93: the renderer retains these arguments in the shell's
        // proposal. Only confirmation sends their values. Routing fields still
        // require a public sink.
        ("cf-space-act", "bindings" | "subjects" | "subject")
        // CLIENT-132: the shell writes this value after the `#` of the viewer's
        // own address bar.
        | ("cf-url-param", "value")
        // The sink check refuses private Markdown that contains an image.
        | ("cf-markdown", "content") => true,
        // The editor binds its own title.
        ("cf-code-editor", "title") => false,
        _ => DRAWN
            .iter()
            .any(|(component, names)| (*component == "*" || *component == tag) && names.contains(&name)),
    }
}

/// Whether the server sends an empty list in place of an array that a
/// component property may not take. It does not refuse the view.
pub fn emptied_property(name: &[u8]) -> bool {
    matches!(name, b"highlights" | b"profiles")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_that_acts_or_returns_in_an_event_is_not_for_the_viewer_alone() {
        for (tag, name) in [
            ("cf-cell-link", "link"),
            ("cf-cell-link", "spaceName"),
            ("cf-checkbox", "aria-label"),
            ("cf-checkbox", "checked"),
            ("cf-chip", "interactive"),
            ("cf-code-editor", "title"),
            ("cf-collapsible", "open"),
            ("cf-copy-button", "text"),
            ("cf-input", "value"),
            ("cf-link-preview", "url"),
            ("cf-list-item", "expanded"),
            ("cf-map", "center"),
            ("cf-map", "markers"),
            ("cf-message-input", "value"),
            ("cf-pattern-install", "patternId"),
            ("cf-profile-badge", "profile"),
            ("cf-profile-badge", "variant"),
            ("cf-select", "items"),
            ("cf-select", "value"),
            ("cf-space-act", "space"),
            ("cf-submit-input", "value"),
            ("cf-textarea", "resize"),
            ("cf-textarea", "value"),
            ("cf-url-param", "name"),
        ] {
            assert!(!viewer_property(tag, name), "{tag} {name}");
        }
        for (tag, name) in [
            ("cf-avatar", "name"),
            ("cf-checkbox", "title"),
            ("cf-markdown", "content"),
            ("cf-pattern-install", "patternTitle"),
            ("cf-space-act", "subject"),
            ("cf-url-param", "value"),
        ] {
            assert!(viewer_property(tag, name), "{tag} {name}");
        }
    }

    #[test]
    fn every_listed_property_takes_what_the_viewer_may_read() {
        assert!(drawn_properties().any(|entry| entry == ("cf-avatar", "name")));
        for (tag, name) in drawn_properties() {
            assert!(viewer_property(tag, name), "{tag} {name}");
        }
    }

    #[test]
    fn only_highlights_and_profiles_arrive_empty_when_private() {
        for (name, emptied) in [("highlights", true), ("profiles", true), ("items", false)] {
            assert_eq!(emptied_property(name.as_bytes()), emptied, "{name}");
        }
    }
}
