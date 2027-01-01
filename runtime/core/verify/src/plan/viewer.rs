//! Component properties whose value can be private to the viewer, and elements that
//! hand out what they get.

use commonfabric_core_ir::plan::{PlanKeys, PlanTable, PlanTemplate, TemplateId, TemplateNode};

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
    ("cf-author", &["value"]),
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
    ("cf-tones", &["notes"]),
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
        // Only accessSpace can leave the page, to look up the root's title.
        ("cf-access", "accessAct" | "accessSubject" | "accessRole" | "accessLimit" | "accessUntil" | "accessMembers") => true,
        // CLIENT-93: the renderer retains these arguments in the shell's
        // proposal. Only confirmation sends their values. Routing fields still
        // require a public sink.
        ("cf-space-act", "bindings" | "subjects" | "subject")
        // CLIENT-132: the shell writes this value after the `#` of the viewer's
        // own address bar.
        | ("cf-url-param", "value")
        // The page draws a picture in Markdown as its `alt` text.
        | ("cf-markdown", "content") => true,
        // The editor binds its own title.
        ("cf-code-editor", "title") => false,
        _ => DRAWN
            .iter()
            .any(|(component, names)| (*component == "*" || *component == tag) && names.contains(&name)),
    }
}

/// Components that hand what they get to somebody or something that no label
/// binds: another program, or another server.
const HAND_OUT: &[&str] = &[
    // The server of the tiles.
    "cf-map",
];

/// Components that only draw for the person who has the page. What leaves by them
/// is an act of that person: `cf-space-act` and `cf-pattern-install` ask the
/// shell for a review, and only the person's own press there sends something.
/// A `cf-copy-button` gives its text to other programs, and only when the person
/// presses it: it ignores a click that a script makes. Its text has to be public.
/// `cf-principal` copies on a press what it shows as text, which can be private
/// to that person anyway.
const DRAW: &str = "
    cf-access cf-author cf-avatar cf-badge cf-button cf-card cf-cell-link cf-cfc-authorship cf-cfc-label
    cf-cfc-render-boundary cf-checkbox cf-chip cf-code-editor cf-collapsible cf-copy-button
    cf-custody-answer cf-drag-source cf-drop-zone cf-empty-state cf-fab cf-file cf-heading
    cf-hover-reveal cf-hstack cf-image-input cf-input cf-keybind cf-link-preview cf-list-item
    cf-markdown cf-message-input cf-pattern-install cf-people cf-person-input cf-principal
    cf-principal-input cf-profile-badge cf-progress cf-render cf-resizable-handle cf-resizable-panel
    cf-resizable-panel-group cf-screen cf-select cf-separator cf-space-act cf-submit-input
    cf-tab cf-tab-list cf-tab-panel cf-tabs cf-tags cf-text cf-textarea cf-theme cf-tones
    cf-url-param cf-vscroll cf-vstack
";

/// Whether a template can have this component. A new one needs a place in one of
/// the two lists.
pub(super) fn component(tag: &str) -> bool {
    let draws = || DRAW.split_ascii_whitespace().any(|name| name == tag);
    HAND_OUT.contains(&tag) || draws()
}

/// Whether a component hands out what it gets. Then it also hands out that it is
/// there, so everyone may have to know why: the row that it is drawn for, and
/// each condition around it. A component that neither list names counts as one
/// that does.
pub fn component_hands_out(tag: &str) -> bool {
    HAND_OUT.contains(&tag) || !component(tag)
}

/// The component whose text other programs get when the person presses it.
const COPIES: &str = "cf-copy-button";

/// Whether the compiler gives a component a template of its own, so that a page
/// can leave out only it: where it hands out what it gets, now or on a press.
pub fn component_stands_alone(tag: &str) -> bool {
    tag == COPIES || component_hands_out(tag)
}

/// Whether a template is only a button that copies its text.
pub fn copies(node: &TemplateNode) -> bool {
    matches!(node, TemplateNode::Component { component, .. } if component.index_key() == COPIES.as_bytes())
}

/// Whether the part of a template that is there without another choice has an
/// element that hands out what it gets. The code of a guest can send it anywhere.
/// An HTML element loads only files that the server gives to this person.
pub fn hands_out(node: &TemplateNode) -> bool {
    let children = match node {
        TemplateNode::Guest { .. } => return true,
        TemplateNode::Component {
            component,
            children,
            ..
        } => {
            if std::str::from_utf8(component.index_key()).map_or(true, component_hands_out) {
                return true;
            }
            children
        }
        TemplateNode::Element { children, .. } | TemplateNode::Fragment { children } => children,
        _ => return false,
    };
    children.iter().any(hands_out)
}

/// Whether the template `id` has an element that hands out what it gets, in a
/// condition or in the rows of a list too.
pub fn hands_out_inside(templates: &PlanTable<TemplateId, PlanTemplate>, id: TemplateId) -> bool {
    let mut pending = vec![id];
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        // A template can refer back to itself.
        if !seen.insert(id) {
            continue;
        }
        let Some(template) = templates.get(&id) else {
            continue;
        };
        if hands_out(&template.root) {
            return true;
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::Region { arms, default, .. } => {
                    pending.extend(arms.values().chain(default));
                }
                TemplateNode::List { item, .. } => pending.push(*item),
                _ => {}
            }
        }
    }
    false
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
            ("cf-list-item", "expanded"),
            ("cf-map", "center"),
            ("cf-map", "markers"),
            ("cf-message-input", "value"),
            ("cf-pattern-install", "patternId"),
            ("cf-profile-badge", "profile"),
            ("cf-profile-badge", "variant"),
            ("cf-select", "items"),
            ("cf-select", "value"),
            ("cf-access", "accessSpace"),
            ("cf-space-act", "space"),
            ("cf-submit-input", "value"),
            ("cf-textarea", "resize"),
            ("cf-textarea", "value"),
            ("cf-url-param", "name"),
        ] {
            assert!(!viewer_property(tag, name), "{tag} {name}");
        }
        for (tag, name) in [
            ("cf-author", "value"),
            ("cf-avatar", "name"),
            ("cf-checkbox", "title"),
            ("cf-markdown", "content"),
            ("cf-pattern-install", "patternTitle"),
            ("cf-access", "accessSubject"),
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
    fn a_component_that_no_list_names_hands_out_what_it_gets() {
        for name in DRAW.split_ascii_whitespace() {
            assert!(component(name) && !component_hands_out(name), "{name}");
        }
        for name in HAND_OUT {
            assert!(component(name) && component_hands_out(name), "{name}");
        }
        assert!(!component("cf-unknown") && component_hands_out("cf-unknown"));
    }

    #[test]
    fn a_template_that_refers_to_itself_is_read_once() {
        use commonfabric_core_ir::plan::{HoleId, TemplateDef, ViewId};
        const ITSELF: TemplateId = TemplateId(0);
        const GUEST: TemplateId = TemplateId(1);
        let templates = |default| -> PlanTable<TemplateId, PlanTemplate> {
            let region = TemplateNode::Region {
                selector: HoleId(0),
                arms: [(0, ITSELF)].into(),
                default,
            };
            let guest = TemplateNode::Component {
                component: "cf-map".into(),
                properties: PlanTable::new(),
                children: vec![],
                events: PlanTable::new(),
            };
            let template = |root| {
                PlanTemplate::from(TemplateDef {
                    view: ViewId(0),
                    root,
                    holes: PlanTable::new(),
                })
            };
            [(ITSELF, template(region)), (GUEST, template(guest))].into()
        };
        assert!(!hands_out_inside(&templates(None), ITSELF));
        assert!(hands_out_inside(&templates(Some(GUEST)), ITSELF));
    }

    #[test]
    fn a_private_list_of_highlights_arrives_empty() {
        assert!(emptied_property(b"highlights"));
        assert!(!emptied_property(b"items"));
    }
}
