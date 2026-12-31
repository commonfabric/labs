//! Positions in a tool view are resolved before either substitution or cutting.

use crate::{Label, ModelView, PartPlace, Span, StatedOrigin, ToolOutcome};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// One part, after inheriting the limits around it. Parents precede children.
pub struct ResolvedPart<'a> {
    /// Index in the provider's list.
    pub index: u32,
    /// Location in the original view.
    pub at: &'a PartPlace,
    /// Index in the resolved list of the nearest enclosing part.
    pub parent: Option<usize>,
    /// What a reader of this part observes, excluding its children.
    pub label: Label,
    /// What a recipient of the whole part by handle would receive.
    pub held: Label,
    origin: Option<&'a StatedOrigin>,
}

fn include(parent: &Label, child: &mut Label) {
    for clause in &parent.0.confidentiality {
        if !child.0.confidentiality.contains(clause) {
            child.0.confidentiality.push(clause.clone());
        }
    }
}

impl ToolOutcome {
    /// Resolves pointers against the unmodified view. A repeated or missing
    /// position has no unambiguous label. The caller supplies the assignment
    /// for a provider's declaration and origin before inheritance.
    pub fn resolve_parts(
        &self,
        outer: &Label,
        assign: impl Fn(&Label, Option<&StatedOrigin>) -> Option<Label>,
    ) -> Result<Vec<ResolvedPart<'_>>, &'static str> {
        if self.parts.is_empty() {
            return Ok(Vec::new());
        }
        let view = self.view.as_ref().ok_or("Missing view for a tool part.")?;
        let mut pointers = BTreeSet::new();
        for reference in &view.field_referents {
            if !pointers.insert(&reference.pointer) {
                return Err("Duplicate reference position in a tool part.");
            }
        }
        if view
            .text
            .iter()
            .any(|s| matches!(s, Span::Referent(id) if *id as usize >= self.referents.len()))
            || view.field_referents.iter().any(|r| {
                r.referent as usize >= self.referents.len()
                    || view
                        .fields
                        .as_ref()
                        .and_then(|v| v.pointer(&r.pointer))
                        .is_none()
            })
        {
            return Err("Unknown reference in a tool part.");
        }
        let mut positions = BTreeMap::new();
        for (index, part) in self.parts.iter().enumerate() {
            if positions.insert(&part.at, index).is_some() {
                return Err("Duplicate part of a tool outcome.");
            }
        }
        let mut fields = BTreeMap::<&str, usize>::new();
        let mut parts: Vec<ResolvedPart> = Vec::with_capacity(positions.len());
        for (at, index) in positions {
            let part = &self.parts[index];
            let parent = match at {
                PartPlace::Text(i) => {
                    view.text
                        .get(*i as usize)
                        .ok_or("Missing span of a tool outcome.")?;
                    None
                }
                PartPlace::Field(path) => {
                    let invalid_escape = path.as_bytes().iter().enumerate().any(|(i, b)| {
                        *b == b'~' && !matches!(path.as_bytes().get(i + 1), Some(b'0' | b'1'))
                    });
                    if invalid_escape
                        || view.fields.as_ref().and_then(|v| v.pointer(path)).is_none()
                    {
                        return Err("Invalid field of a tool outcome.");
                    }
                    let parent = path
                        .rmatch_indices('/')
                        .find_map(|(i, _)| fields.get(&path[..i]).copied());
                    fields.insert(path, parts.len());
                    parent
                }
            };
            let origin = part
                .origin
                .as_ref()
                .or_else(|| parent.and_then(|p| parts[p].origin))
                .or(self.origin.as_ref());
            let stated = self
                .labels
                .get(part.label as usize)
                .ok_or("Unknown part label.")?;
            let mut label = assign(stated, origin).ok_or("Invalid origin of a tool part.")?;
            include(parent.map_or(outer, |p| &parts[p].label), &mut label);
            parts.push(ResolvedPart {
                index: index as u32,
                at,
                parent,
                held: label.clone(),
                label,
                origin,
            });
        }
        for i in (0..parts.len()).rev() {
            if let Some(p) = parts[i].parent {
                parts[p].held = parts[p].held.join(&parts[i].held);
            }
        }
        Ok(parts)
    }
}

impl ModelView {
    /// References whose last typed mention disappeared with a withheld
    /// part. A referent with no typed position belongs to the outer view.
    pub fn withheld_referents(&self, shown: &Self) -> BTreeSet<usize> {
        fn names(view: &ModelView) -> impl Iterator<Item = usize> + '_ {
            view.text
                .iter()
                .filter_map(|s| match s {
                    Span::Referent(id) => Some(*id as usize),
                    Span::Text(_) => None,
                })
                .chain(view.field_referents.iter().map(|r| r.referent as usize))
        }
        let mut hidden = BTreeSet::new();
        if !std::ptr::eq(self, shown) {
            hidden.extend(names(self));
            for id in names(shown) {
                hidden.remove(&id);
            }
        }
        hidden
    }
}

impl PartPlace {
    /// Whether a reference occurs inside this part of the remaining view.
    pub fn names(&self, view: &ModelView, index: usize) -> bool {
        match self {
            Self::Text(i) => {
                matches!(view.text.get(*i as usize),Some(Span::Referent(id)) if *id as usize == index)
            }
            Self::Field(path) => view
                .field_referents
                .iter()
                .any(|r| r.referent as usize == index && relative(&r.pointer, path).is_some()),
        }
    }

    /// Saves only this subtree, with the referents it names.
    pub fn content(&self, outcome: &ToolOutcome) -> Value {
        let source = outcome.view.as_ref().expect("resolved part");
        let mut view = ModelView::default();
        let mut referents = Vec::new();
        let mut indices = BTreeMap::new();
        let mut remap = |id: u32| {
            *indices.entry(id).or_insert_with(|| {
                let index = referents.len() as u32;
                referents.push(outcome.referents[id as usize].clone());
                index
            })
        };
        match self {
            Self::Text(i) => view.text.push(match &source.text[*i as usize] {
                Span::Referent(id) => Span::Referent(remap(*id)),
                span => span.clone(),
            }),
            Self::Field(path) => {
                view.fields = source
                    .fields
                    .as_ref()
                    .and_then(|v| v.pointer(path))
                    .cloned();
                for r in &source.field_referents {
                    if let Some(pointer) = relative(&r.pointer, path) {
                        view.field_referents.push(crate::FieldReferent {
                            pointer: pointer.into(),
                            referent: remap(r.referent),
                        });
                    }
                }
            }
        }
        json!({"view": view, "referents": referents})
    }

    /// Replaces the part before any of the referents still visible are expanded.
    pub fn withhold(&self, view: &mut ModelView, handle: &str) {
        match self {
            Self::Text(i) => view.text[*i as usize] = Span::Text(format!("[withheld {handle}]")),
            Self::Field(path) => {
                *view.fields.as_mut().unwrap().pointer_mut(path).unwrap() =
                    json!({"withheld":handle});
                view.field_referents
                    .retain(|r| relative(&r.pointer, path).is_none());
            }
        }
    }
}

fn relative<'a>(at: &'a str, parent: &str) -> Option<&'a str> {
    at.strip_prefix(parent)
        .filter(|s| s.is_empty() || s.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallId, Class, Cut, FieldReferent, Handle, HeldValue, Referent, ShownView};

    fn notes() -> ToolOutcome {
        let mut out: ToolOutcome =
            serde_json::from_str(include_str!("../examples/ToolOutcome.parts.json")).unwrap();
        let view = out.view.as_mut().unwrap();
        view.fields = Some(json!({"row":{"note":"held","id":null},"visible":null}));
        view.text.push(Span::Referent(0));
        view.field_referents = vec![
            FieldReferent {
                pointer: "/row/id".into(),
                referent: 1,
            },
            FieldReferent {
                pointer: "/visible".into(),
                referent: 0,
            },
        ];
        for identity in ["visible", "private"] {
            out.referents.push(Referent {
                identity: identity.into(),
                kind: "cell".into(),
                space: None,
                label: Some(Label::default()),
                shape: "note".into(),
            });
        }
        out.parts[0].at = PartPlace::Field("/row/id".into());
        out.parts[1].at = PartPlace::Field("/row".into());
        out.parts.push(crate::OutcomePart {
            at: PartPlace::Text(1),
            label: 0,
            origin: None,
        });
        out
    }

    #[test]
    fn a_held_subtree_has_local_reference_indexes_and_the_enclosing_limits() {
        let out = notes();
        let outer: Label =
            serde_json::from_value(json!({"confidentiality":[[{"user":"bob"}]],"integrity":[]}))
                .unwrap();
        let parts = out
            .resolve_parts(&outer, |label, _| Some(label.clone()))
            .unwrap();
        let row = parts.iter().position(|p| p.index == 1).unwrap();
        let child = parts.iter().find(|p| p.index == 0).unwrap();
        assert_eq!(child.parent, Some(row));
        assert_eq!(child.label, parts[row].held);
        assert_eq!(child.label.0.confidentiality.len(), 2);
        let original = out.view.as_ref().unwrap();
        assert!(parts[row].at.names(original, 1));
        assert!(!parts[row].at.names(original, 0));
        let held = parts[row].at.content(&out);
        assert_eq!(held["referents"], json!([out.referents[1]]));
        assert_eq!(
            held["view"]["field_referents"],
            json!([{"pointer":"/id","referent":0}])
        );
        let mut shown = original.clone();
        parts[row].at.withhold(&mut shown, "h_row");
        assert_eq!(
            shown.fields.as_ref().unwrap()["row"],
            json!({"withheld":"h_row"})
        );
        assert_eq!(original.withheld_referents(&shown), BTreeSet::from([1]));
        let text = PartPlace::Text(1);
        assert!(text.names(original, 0));
        assert_eq!(text.content(&out)["referents"], json!([out.referents[0]]));
        text.withhold(&mut shown, "h_text");
        assert_eq!(shown.text[1], Span::Text("[withheld h_text]".into()));
        assert_eq!(original.withheld_referents(&shown), BTreeSet::from([1]));
        assert!(original.withheld_referents(original).is_empty());
        assert!(
            PartPlace::Text(0).content(&out)["referents"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn every_part_and_reference_needs_a_distinct_resolvable_place() {
        let invalid = |out: ToolOutcome| {
            assert!(
                out.resolve_parts(&Label::default(), |l, _| Some(l.clone()))
                    .is_err()
            );
        };
        for at in [
            PartPlace::Text(5),
            PartPlace::Field("/x~9".into()),
            PartPlace::Field("/missing".into()),
            PartPlace::Field("/row".into()),
        ] {
            let mut out = notes();
            out.parts[0].at = at;
            invalid(out);
        }
        let mut out = notes();
        out.parts[0].label = 9;
        invalid(out);
        let mut out = notes();
        out.view.as_mut().unwrap().field_referents[0].pointer = "/visible".into();
        invalid(out);
        let mut out = notes();
        out.view.as_mut().unwrap().field_referents[0].pointer = "/missing".into();
        invalid(out);
        let mut out = notes();
        out.view.as_mut().unwrap().text.push(Span::Referent(2));
        invalid(out);
        let mut out = notes();
        assert!(out.resolve_parts(&Label::default(), |_, _| None).is_err());
        out.view = None;
        invalid(out.clone());
        out.parts.clear();
        assert!(
            out.resolve_parts(&Label::default(), |_, _| None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn whole_and_partial_handles_cannot_be_confused_with_a_shortened_view() {
        let call = CallId::from("run:reply:0");
        assert_ne!(
            HeldValue::identity(&call),
            HeldValue::part_identity(&call, 0)
        );
        assert_ne!(
            HeldValue::part_identity(&call, 0),
            HeldValue::part_identity(&call, 1)
        );
        let handle = Handle::from("h_note");
        let mut shown = ShownView::withheld(Some(&handle));
        assert_eq!(shown.held(), Some(handle));
        assert_eq!(ShownView::withheld(None).held(), None);
        let cut = Cut {
            shown_bytes: 3,
            whole_bytes: 7,
        };
        assert!(cut.note().contains("3 of its 7"));
        shown.cut = Some(cut);
        assert_eq!(shown.held(), None);
        let fields = json!({"ok":true});
        assert_eq!(Cut::whole(String::new(), Some(&fields)), fields.to_string());
        assert_eq!(Cut::whole("ok".into(), None), "ok");
        assert_eq!(
            Cut::whole("ok".into(), Some(&fields)),
            format!("ok\n\n{fields}")
        );
    }

    #[test]
    fn the_classes_of_a_tool_failure_keep_their_wire_names() {
        for (class, name) in [
            (Class::unsupported(), "unsupported"),
            (Class::configuration(), "configuration"),
            (Class::gateway(), "gateway"),
            (Class::interrupted(), "interrupted"),
            (Class::superseded(), "superseded"),
            (Class::timeout(), "timeout"),
            (Class::fault(), "fault"),
            (Class::plan_changed(), "plan-changed"),
            (Class::unknown_effect(), "unknown-effect"),
            (Class::declined(), "declined"),
            (Class::evidence(), "evidence"),
            (Class::invalid(), "invalid"),
            (Class::not_found(), "not-found"),
        ] {
            assert_eq!(serde_json::to_value(&class).unwrap(), name);
            assert_eq!(class, Class::new(name).unwrap());
        }
    }
}
