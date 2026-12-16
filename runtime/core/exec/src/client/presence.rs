//! Client room projections and the core's release decision for a field.

use super::*;
use commonfabric_core_kernel::{
    IntegrityAtom, IntegrityPattern, Label, can_write, integrity_satisfies_floor, join_labels,
};
use commonfabric_core_store::schema::{Role, Value as Stored};

/// A decision at the same policy position as the subscription.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub readable: bool,
    pub writable: bool,
    declared: Label,
}

impl Grant {
    /// The actor is authenticated independently of the proposed data label.
    pub fn resolve(
        role: Role,
        principal: &str,
        readable: bool,
        declared: Label,
        required: &[IntegrityPattern],
    ) -> Self {
        let evidence = [IntegrityAtom::AuthoredBy {
            sender: principal.into(),
            message_id: None,
        }];
        let readable = readable && role >= Role::Reader;
        Self {
            readable,
            writable: readable
                && role >= Role::Writer
                && integrity_satisfies_floor(&evidence, required, &Default::default()),
            declared,
        }
    }

    pub fn flows(&self, label: &Label) -> bool {
        can_write(label, &self.declared)
    }
}

/// Field reads in the mounted template tree, including nested lists.
pub fn fields(plan: &ExecutablePlan, policy: &BrowserPolicy, root: ViewId) -> PlanKeys<FieldUse> {
    let mut result = PlanKeys::new();
    if !plan.relations.values().any(|r| {
        r.fields.values().any(|f| {
            matches!(
                f.storage,
                StorageClass::Presence | StorageClass::CollaborativeText
            )
        })
    }) {
        return result;
    }
    let mut seen = PlanKeys::new();
    let mut views = vec![root];
    let mut templates = Vec::new();
    let mut visited = PlanKeys::new();
    while let Some(view) = views.pop() {
        if !seen.insert(view) {
            continue;
        }
        let Some(def) = plan.views.get(&view) else {
            continue;
        };
        for input in &def.inputs {
            match input {
                ViewInput::Binding { input } => {
                    if let Some(field) = policy.inputs.get(input)
                        && plan.relations[&field.relation].fields[&field.field].storage
                            == StorageClass::Presence
                    {
                        result.insert(field.clone());
                    }
                }
                ViewInput::View { view } => views.push(*view),
                _ => {}
            }
        }
        result.extend(plan.queries[&def.query].presence_fields(plan));
        if let Some(editors) = plan.interface.text_editors.get(&view) {
            result.extend(
                editors
                    .values()
                    .filter_map(|i| policy.inputs.get(i).cloned()),
            );
        }
        templates.extend(def.template);
        while let Some(template) = templates.pop() {
            if !visited.insert(template) {
                continue;
            }
            let mut nodes = vec![&plan.templates[&template].root];
            while let Some(node) = nodes.pop() {
                match node {
                    TemplateNode::Element { children, .. }
                    | TemplateNode::Component { children, .. }
                    | TemplateNode::Fragment { children } => nodes.extend(children),
                    TemplateNode::List { item, view, .. } => {
                        templates.push(*item);
                        views.push(*view);
                    }
                    TemplateNode::Region { arms, default, .. } => {
                        templates.extend(arms.values().chain(default))
                    }
                    _ => {}
                }
            }
        }
    }
    result
}

pub(super) fn preview(
    world: &World,
    plan: &ExecutablePlan,
    request: &BrowserSubscription,
    pending: &[Pending],
    local: &[SessionOverlay],
    partition: &[u8],
) -> Option<World> {
    let mut preview = None;
    for event in pending.iter().filter(|event| same_target(request, event)) {
        for edit in &event.edits {
            let RowChange::Set(key, field, _) = &edit.change else {
                continue;
            };
            if plan.relations[&key.relation].fields[field].storage != StorageClass::Presence
                || local.iter().any(|state| {
                    state.ordinal > event.ordinal
                        && state.space == event.space
                        && state.plan == event.plan
                        && state.instance == event.instance
                        && state.replaces(edit)
                })
            {
                continue;
            }
            crate::runtime::apply_rows(
                preview.get_or_insert_with(|| world.clone()),
                std::slice::from_ref(edit),
                partition,
            );
        }
    }
    preview
}

/// Only committed overlays can produce transmissions. Pending edits remain
/// visible to the renderer until the event outcome settles them.
pub struct Publication {
    pub sub: u32,
    pub space: [u8; 32],
    pub instance: [u8; 32],
    pub field: u32,
    pub label: Label,
    pub value: Option<Stored>,
    pub caret: bool,
}

pub type Entries = PlanTable<u64, (Text, Datum)>;

impl BrowserCore {
    pub fn publications(&mut self) -> Vec<Publication> {
        let mut result = Vec::new();
        for id in self.snapshots.keys().copied().collect::<Vec<_>>() {
            let snapshot = &self.snapshots[&id];
            let request = snapshot.request.clone();
            let installed = self.plans[&request.plan].clone();
            let plan = installed.verified();
            let fields = fields(&plan, &snapshot.policy, request.view);
            if fields.is_empty() {
                continue;
            }
            let Ok(space) = request.space.as_slice().try_into() else {
                continue;
            };
            let Ok(policy) = self.delivery_policy(id) else {
                continue;
            };
            let Ok(world) = self.world(&request, &policy) else {
                continue;
            };
            for field in fields {
                let def = &plan.relations[&field.relation].fields[&field.field];
                let caret = def.storage == StorageClass::CollaborativeText;
                let key = session_key(policy.instance, field.relation, policy.partition);
                let mut label = Label::default();
                let mut value = None;
                if !caret
                    && let Some(datum) = world
                        .rows
                        .get(&key)
                        .and_then(|row| row.fields.get(&field.field))
                {
                    let Ok(packed) = views::Field::pack(&plan, &def.ty, datum, &self.labels) else {
                        continue;
                    };
                    for part in packed.labels {
                        label = join_labels(&label, &part);
                    }
                    value = packed.value;
                }
                let Some(declared) = world.field_labels.get(&(field.relation, field.field)) else {
                    continue;
                };
                if !views::portable(&self.labels, declared)
                    .is_ok_and(|target| can_write(&label, &target))
                {
                    continue;
                }
                result.push(Publication {
                    sub: id,
                    space,
                    instance: policy.instance,
                    field: field.field.0,
                    label,
                    value,
                    caret,
                });
            }
        }
        result
    }

    /// Replaces one remote snapshot without advancing any delivery sequence.
    pub fn replace_presence(
        &mut self,
        sub: u32,
        column: u32,
        entries: Vec<(u64, [u8; 32], Stored)>,
    ) -> Result<(), Refusal> {
        let snapshot = self.snapshots.get(&sub).ok_or(Refusal::Missing)?;
        let request = snapshot.request.clone();
        let installed = self.plans[&request.plan].clone();
        let plan = installed.verified();
        let field = fields(&plan, &snapshot.policy, request.view)
            .into_iter()
            .find(|f| {
                f.field.0 == column
                    && plan.relations[&f.relation].fields[&f.field].storage
                        == StorageClass::Presence
            })
            .ok_or(Refusal::Missing)?;
        let policy = self.delivery_policy(sub)?;
        let world = self.world(&request, &policy)?;
        let declared = &world.field_labels[&(field.relation, field.field)];
        let ty = &plan.relations[&field.relation].fields[&field.field].ty;
        let refs = world
            .rows
            .keys()
            .map(|k| (*k.id.as_bytes(), k.relation))
            .collect();
        let mut rows = Entries::new();
        for (number, principal, value) in entries {
            let name = commonfabric_core_identity::MlDsa65Did::from_digest(principal).to_string();
            if let Ok(value) = image::decode(&plan, ty.ty, value, declared, &refs, 0)
                && number != 0
                && valid_input(&plan, ty, &value)
            {
                rows.insert(number, (name.as_str().into(), value));
            }
        }
        self.presence.insert((sub, field), rows);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t_label_41_presence_requires_read_access_write_role_integrity_and_flow() {
        let public = Label::default();
        let private = Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            ..Default::default()
        };
        let grant = |role, access| Grant::resolve(role, "ada", access, public.clone(), &[]);
        let writer = grant(Role::Writer, true);
        assert!(writer.readable && writer.writable && writer.flows(&public));
        assert!(!writer.flows(&private));
        let reader = grant(Role::Reader, true);
        assert!(reader.readable && !reader.writable);
        assert!(!grant(Role::Sender, true).readable);
        assert!(!grant(Role::Writer, false).writable);
        let taster = [IntegrityPattern::AuthoredBy {
            sender: Some("ada".into()),
            message_id: None,
        }];
        assert!(Grant::resolve(Role::Writer, "ada", true, private.clone(), &taster).writable);
        assert!(!Grant::resolve(Role::Writer, "bob", true, private, &taster).writable);
    }
}
