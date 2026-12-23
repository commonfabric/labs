//! Resolve a reviewed control from the published tree and its confirmed
//! row. The page cannot choose the text, labels, plan, handler or positions.
use super::*;
use commonfabric_core_kernel::Label;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewTerms {
    pub action: String,
    pub surface: String,
    pub integrity: Vec<String>,
    pub template: [u8; 32],
    pub node: u32,
    pub handler: u32,
    pub view: u32,
    pub window_id: u32,
    pub root_view: u32,
    pub row: [u8; 32],
    pub owner: [u8; 32],
    pub space_position: u64,
    pub user_position: Option<u64>,
    pub disclosed: BTreeMap<String, (String, u32, Vec<Label>)>,
    pub inputs: BTreeMap<String, String>,
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::Text(s) | Value::Principal(s) => String::from_utf16(&s.to_utf16()).ok(),
        Value::Bool(v) => Some(v.to_string()),
        Value::Int(v) => Some(v.to_string()),
        _ => None,
    }
}

impl BrowserCore {
    /// Only an unambiguous, confirmed owner can supply a disclosure.
    pub fn review_terms(&self, id: u32, gesture: &Gesture) -> Option<ReviewTerms> {
        let (_, mount) = self
            .subscriptions
            .mounted_for(&gesture.instance, Some(id))?;
        let snapshot = self.snapshots.get(&id)?;
        if snapshot.needs_paint || snapshot.awaiting_resume || snapshot.request.plan != mount.plan {
            return None;
        }
        let plan = self.plans.get(&mount.plan)?.verified();
        let template = plan.executable().templates.get(&mount.template)?;
        let (name, event, guest) =
            render::event_binding(&template.root, &mut (gesture.binding as usize))?;
        let EventBindingTarget::Reviewed {
            handler,
            node,
            discloses,
        } = &event.target
        else {
            return None;
        };
        if guest || name != &gesture.event_type {
            return None;
        }
        let row = mount.row.as_ref()?;
        let mut candidates = snapshot
            .views
            .iter()
            .filter(|((view, _), _)| *view == template.view)
            .flat_map(|((_, slot), window)| {
                window
                    .rows
                    .iter()
                    .filter(|r| r.id == row.id)
                    .map(move |r| (*slot, window, r))
            });
        let (window_id, window, confirmed) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let mut disclosed = BTreeMap::new();
        for hole in discloses {
            let column = template.holes.get(hole)?.field;
            let value = text(&row.field(column).ok()?.value)?;
            let field = confirmed.fields.get(&column.0)?;
            // A predicted row may reuse the confirmed row's identity. Never
            // put its new text under the old field's disclosure label.
            use commonfabric_core_store::schema::Value as Stored;
            let delivered = match field.value.as_ref()? {
                Stored::Text(bytes) => std::str::from_utf8(bytes).ok()?.to_owned(),
                Stored::Bool(b) => b.to_string(),
                Stored::Int(i) => i.to_string(),
                _ => return None,
            };
            if delivered != value {
                return None;
            }
            let labels = [&window.existence, &confirmed.label]
                .into_iter()
                .chain(&field.labels)
                .cloned()
                .collect();
            disclosed.insert(hole.0.to_string(), (value, column.0, labels));
        }
        let row = *row.id.as_bytes();
        let owner = if snapshot.request.view == template.view {
            snapshot.request.instance.as_slice().try_into().ok()?
        } else {
            row
        };
        let mut inputs = BTreeMap::new();
        for (key, value) in &gesture.payload {
            let GesturePayload::Literal(literal) = value else {
                return None;
            };
            inputs.insert(
                String::from_utf16(&key.to_utf16()).ok()?,
                text(&Value::literal(literal, &self.labels.public()))?,
            );
        }
        let (control, contract) = template.reviewed_action(*node, &plan.executable().constants)?;
        if !std::ptr::eq(control, event) {
            return None;
        }
        Some(ReviewTerms {
            action: contract.action,
            surface: contract.trusted_pattern,
            integrity: contract.required_event_integrity,
            template: template_hash(template).ok()?,
            node: *node,
            handler: handler.0,
            view: template.view.0,
            window_id,
            root_view: snapshot.request.view.0,
            row,
            owner,
            space_position: snapshot.space_position,
            user_position: snapshot.user_position,
            disclosed,
            inputs,
        })
    }
}
