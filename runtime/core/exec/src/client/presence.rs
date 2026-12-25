//! Client room projections and the core's release decision for a field.

use super::*;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern, integrity_satisfies_floor};
use commonfabric_core_kernel::{Label, can_write, join_labels};
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_store::schema::Role;
use commonfabric_core_store::schema::Value as Stored;

/// A decision at the same policy position as the subscription.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub readable: bool,
    pub writable: bool,
    declared: Label,
    actor: IntegrityAtom,
    required: Vec<IntegrityPattern>,
    pub(super) ceilings: Vec<Label>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Grant {
    /// The actor is authenticated independently of the proposed data label.
    pub fn resolve(
        role: Role,
        principal: &str,
        readable: bool,
        declared: Label,
        required: &[IntegrityPattern],
    ) -> Self {
        let actor = IntegrityAtom::AuthoredBy {
            sender: principal.into(),
            message_id: None,
        };
        let readable = readable && role >= Role::Reader;
        Self {
            readable,
            writable: readable
                && role >= Role::Writer
                && integrity_satisfies_floor(
                    std::slice::from_ref(&actor),
                    required,
                    &Default::default(),
                ),
            declared,
            actor,
            required: required.to_vec(),
            ceilings: Vec::new(),
        }
    }

    /// Every reader must be covered by the publication's confidentiality.
    pub fn accepts_label(&self, label: &Label) -> bool {
        can_write(label, &self.declared) && self.ceilings.iter().all(|c| can_write(label, c))
    }

    /// Check the publishing session's evidence together with the value's.
    pub fn flows(&self, label: &Label) -> bool {
        if !self.accepts_label(label) {
            return false;
        }
        if self.required.is_empty() {
            return true;
        }
        let mut evidence = label.integrity.clone();
        evidence.push(self.actor.clone());
        integrity_satisfies_floor(&evidence, &self.required, &Default::default())
    }
}

pub(super) fn declared<'a>(world: &'a World, field: &FieldUse) -> Result<&'a TimedLabel, Refusal> {
    world
        .field_labels
        .get(&(field.relation, field.field))
        .ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })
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
    pub label: Option<Label>,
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
                // A missing publication still carries membership. Only an
                // admitted write with an absent value clears a remote entry.
                let write = (|| {
                    let target = declared(&world, &field).ok()?;
                    let target = views::portable(&self.labels, target).ok()?;
                    let mut label = Label::default();
                    let mut value = None;
                    if !caret
                        && let Some(datum) = world
                            .rows
                            .get(&key)
                            .and_then(|row| row.fields.get(&field.field))
                    {
                        let packed =
                            views::Field::pack(&plan, &def.ty, datum, &self.labels).ok()?;
                        for part in packed.labels {
                            label = join_labels(&label, &part);
                        }
                        value = packed.value;
                    }
                    can_write(&label, &target).then_some((label, value))
                })();
                let (label, value) = write.unzip();
                result.push(Publication {
                    sub: id,
                    space,
                    instance: policy.instance,
                    field: field.field.0,
                    label,
                    value: value.flatten(),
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
        let snapshot = self.snapshots.get(&sub).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Missing
        })?;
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
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            })?;
        let policy = self.delivery_policy(sub)?;
        let world = self.world(&request, &policy)?;
        let declared = declared(&world, &field)?;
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
        self.painted = None;
        self.presence.insert((sub, field), rows);
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_missing_presence_label_refuses_the_room() {
        let field = FieldUse {
            relation: RelationId(1),
            field: FieldId(2),
        };
        assert!(matches!(
            declared(&World::default(), &field),
            Err(Refusal::Refused)
        ));
    }

    #[test]
    fn publication_requires_the_actor_and_value_evidence() {
        let by = |sender: &str| IntegrityPattern::AuthoredBy {
            sender: Some(sender.into()),
            message_id: None,
        };
        let grant = Grant::resolve(
            Role::Writer,
            "ada",
            true,
            Label::default(),
            &[by("ada"), by("bob")],
        );
        assert!(!grant.flows(&Label::default()));
        let value = Label {
            integrity: vec![IntegrityAtom::AuthoredBy {
                sender: "bob".into(),
                message_id: None,
            }],
            ..Default::default()
        };
        assert!(grant.flows(&value));
        assert!(!grant.writable);
    }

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
