//! The addresses of the instances that a page shows and opens itself
//! (CLIENT-41). The page's delivery holds the reference, and the server that
//! stores the instance evaluates it for a subscription of its own.

use super::*;
use crate::protocol::Choice;
use commonfabric_core_exec::{Datum, client::projected::Owner};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel, links::may_open};
use commonfabric_core_store::{
    instances::ExternalInstance,
    members::{Members, Subject},
};

/// The canonical address of `target`, which can be in a space of any node of
/// this deployment.
pub(crate) fn address(
    authority: &commonfabric_core_address::Authority,
    target: &ExternalInstance,
) -> Option<String> {
    use commonfabric_core_address::{Address, Entity};
    let entity = Entity::Row(*target.instance.as_bytes());
    let space = crate::auth::did(&target.space);
    Address::new(authority.clone(), Some(space), Some(entity), vec![])
        .ok()
        .map(|address| address.to_string())
}

/// Those who can see that a person opened an instance of `plan`: the readers of
/// its space, if the pattern shows who is present. `None` means nobody.
pub(crate) fn watchers(plan: &ExecutablePlan, members: &Members) -> Option<Label> {
    use commonfabric_core_ir::plan::StorageClass::{CollaborativeText, Presence};
    let mut fields = plan.relations.values().flat_map(|r| r.fields.values());
    let shown = fields.any(|field| matches!(field.storage, Presence | CollaborativeText))
        || plan.queries.values().any(|query| query.reads_presence());
    if !shown {
        return None;
    }
    let entries = members.snapshot().unwrap_or_default();
    let mut readers = vec![];
    for entry in entries.iter().filter(|entry| entry.member.role.can_read()) {
        match entry.member.subject {
            Subject::Group(_) => {}
            Subject::Everyone => return Some(Label::default()),
            Subject::Principal(id) => readers.push(Atom::User(subject(id))),
        }
    }
    if readers.is_empty() {
        // A fenced member relation does not say who reads the space.
        return Some(Label::default());
    }
    Some(Label {
        confidentiality: vec![readers],
        ..Default::default()
    })
}

/// The labels of everything that selected a part. `None` if one of them has no
/// portable form, so that nobody can be shown to read it.
#[derive(Clone)]
pub(super) struct Selection(Option<Vec<Label>>);

impl Default for Selection {
    fn default() -> Self {
        Self(Some(vec![]))
    }
}

impl Selection {
    /// What chose a page, whose own subscription does not name the labels.
    pub(super) fn of_page(choice: Choice) -> Self {
        match choice {
            Choice::Public => Self::default(),
            Choice::Private => Self(None),
        }
    }

    fn add(&mut self, label: Option<Label>) {
        match (&mut self.0, label) {
            (Some(labels), Some(label)) => {
                if !label.confidentiality.is_empty() && !labels.contains(&label) {
                    labels.push(label);
                }
            }
            (labels, _) => *labels = None,
        }
    }

    fn observe<'a>(
        &mut self,
        dictionary: &LabelDictionary,
        labels: impl IntoIterator<Item = &'a TimedLabel>,
    ) {
        for label in labels {
            self.add(views::portable(dictionary, label).ok());
        }
    }

    /// Adds what selected `owner` on a page that shows `image`: the rows and
    /// regions around it, its own row, and the views that hold these.
    pub(super) fn within(
        &self,
        plan: &ExecutablePlan,
        owner: &Owner,
        path: &BTreeSet<ViewId>,
        image: &views::Image,
        dictionary: &LabelDictionary,
    ) -> Self {
        let mut selection = self.clone();
        let view = plan.templates[&owner.template].view;
        for ((id, _), output) in image {
            if *id == view || path.contains(id) {
                selection.add(Some(output.existence.clone()));
            }
        }
        selection.observe(dictionary, &owner.selected_by);
        selection.observe(dictionary, [&owner.row.record.label]);
        selection
    }

    /// Adds a value that selected a part, with the presence of an optional one.
    pub(super) fn chosen(&mut self, value: &Datum, dictionary: &LabelDictionary) {
        self.observe(dictionary, [&value.label]);
        if let Value::Some(inner) = &*value.value {
            self.observe(dictionary, [&inner.label]);
        }
    }

    /// Whether the page may open the part without an act of the person.
    /// `watchers` tells who would see it.
    pub(super) fn opening(&self, watchers: impl FnOnce() -> Option<Label>) -> views::Opening {
        let opens = match &self.0 {
            Some(labels) if labels.is_empty() => return views::Opening::Public,
            Some(labels) => may_open(labels, watchers().as_ref()),
            None => watchers().is_none(),
        };
        if opens {
            views::Opening::Private
        } else {
            views::Opening::Asks
        }
    }
}
