//! The states of the `once` and `agent` calls that a page shows (LANG-136).
use super::*;
use commonfabric_core_exec::{RowKey, cfc::exchange_records, issues};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::image::{Row, RowLabels};
use std::cell::RefCell;

/// The fields of a state that name the instance of the call and the person whom
/// its event ran as.
const INSTANCE: u32 = 0;
const ACTOR: u32 = 7;
/// The field of a state that holds what the call reads as.
const OUTPUT: u32 = 11;

/// The relations that hold the states of the calls that `view` reads. Its plan
/// does not list them among the inputs of the view.
pub(super) fn read_by(plan: &ExecutablePlan, view: ViewId) -> BTreeSet<RelationId> {
    if !any(plan) {
        return Default::default();
    }
    let query = &plan.queries[&plan.views[&view].query];
    issues::markers(plan, query.dependencies(plan).functions).unwrap_or_else(|| {
        let rules = plan.rules.keys().map(|id| RelationId(id.0));
        rules.filter(|&id| caller(plan, id).is_some()).collect()
    })
}

/// The relations that hold the states of the calls that the views of `plan` read.
pub(super) fn read_by_views(plan: &ExecutablePlan) -> BTreeSet<RelationId> {
    let views = plan.views.keys();
    views.flat_map(|&view| read_by(plan, view)).collect()
}

/// Whether only the server can evaluate `view`, which reads the calls whose
/// states `states` hold. It alone knows which state is the current one of a call
/// with a key, and it has the rows that a result refers to.
pub(super) fn on_server(
    plan: &ExecutablePlan,
    view: ViewId,
    states: &BTreeSet<RelationId>,
) -> bool {
    let query = &plan.queries[&plan.views[&view].query];
    issues::keyless(plan, query.dependencies(plan).functions) != Some(true)
        || states.iter().any(|relation| {
            let output = &plan.relations[relation].fields[&FieldId(OUTPUT)];
            plan.holds_reference(output.ty.ty, |_| true)
        })
}

/// Whether the plan makes any call.
pub(super) fn any(plan: &ExecutablePlan) -> bool {
    (plan.rules.keys()).any(|id| caller(plan, RelationId(id.0)).is_some())
}

/// The label classes of a state that a reader of the call needs.
#[derive(Clone, Copy, Debug)]
pub(super) struct Classes {
    pub existence: u32,
    pub output: u32,
}

/// The call reads the label of its output and that of the state's existence, and
/// no other of the row.
pub(super) fn classes(row: &Row) -> Classes {
    let output = row.field_labels.get(&OUTPUT);
    Classes {
        existence: row.labels.existence,
        output: *output.unwrap_or(&row.labels.derived),
    }
}

/// The states among `states` that need a class of `outside`. The value says
/// whether that is so only for the result.
pub(super) fn unread<'a>(
    states: impl Iterator<Item = (&'a RowKey, &'a Classes)>,
    outside: &BTreeSet<u32>,
) -> BTreeMap<RowKey, bool> {
    let unread = states.filter_map(|(key, class)| {
        let known = !outside.contains(&class.existence);
        (!known || outside.contains(&class.output)).then(|| (key.clone(), known))
    });
    unread.collect()
}

/// Whether two policies give a page the same rights to read. The release takes
/// the fact that the reader has a role in the space out of the policy that the
/// page keeps.
pub(super) fn same_access(a: &BrowserPolicy, b: &BrowserPolicy) -> bool {
    let same = |a: &[Atom], b: &[Atom]| {
        let kept = |fact: &&Atom| !matches!(fact, Atom::SpaceReader { .. });
        a.iter().filter(kept).eq(b.iter().filter(kept))
    };
    a.viewer_role == b.viewer_role
        && same(&a.access.facts, &b.access.facts)
        && same(&a.access.display, &b.access.display)
        && a.access.required == b.access.required
        && a.access.limit == b.access.limit
        && a.access.granted == b.access.granted
}

/// Where the call whose states `relation` holds is made, and in which scope.
pub(super) fn caller(plan: &ExecutablePlan, relation: RelationId) -> Option<(SiteId, Scope)> {
    match plan.rules.get(&RuleId(relation.0))?.principal {
        RulePrincipal::Writer { site, scope, .. } => Some((site, scope)),
        _ => None,
    }
}

/// Whether `row` is a state of a call of `instance`, and of `person` where each
/// person has one. The owner of the row does not say so, because the state of a
/// call in a list has the calling row as its owner.
pub(super) fn belongs(scope: Scope, row: &Row, instance: &[u8; 32], person: PrincipalId) -> bool {
    let names = |field, id: &[u8; 32]| matches!(row.fields.get(&field), Some(Stored::Bytes(bytes)) if bytes == id);
    names(INSTANCE, instance)
        && match scope {
            Scope::PerSpace => row.partition == 0,
            _ => row.partition == partition(person) && names(ACTOR, &person.0),
        }
}

/// The header of a stored row. That of a state has the fields that say whose it
/// is.
pub(super) fn header(
    plan: &ExecutablePlan,
    relation: RelationId,
    source: &image::RelationImage,
    slot: image::Slot,
) -> Option<Row> {
    let mut row = source.row_header(slot)?;
    if caller(plan, relation).is_some() {
        for field in [INSTANCE, ACTOR] {
            if let Some(value) = source.field(slot, field) {
                row.fields.insert(field, value);
            }
        }
    }
    Some(row)
}

/// What a page may hold of the states of its calls.
pub(super) struct States<'a> {
    release: Release<'a>,
    identity: &'a SpaceIdentity,
    session: commonfabric_core_exec::cfc::Session,
    display: Clearance,
    labels: &'a LabelStore,
    dictionary: RefCell<LabelDictionary>,
    /// What `readable` has found.
    classes: RefCell<BTreeMap<u32, bool>>,
    roots: &'a roots::Roots,
    actor: ActingSession,
    relations: BTreeSet<RelationId>,
}

impl BrowserBindings {
    /// What the page of `release` may hold of the states in `relations`, or
    /// nothing if these hold no states.
    pub(super) fn call_states<'a>(
        &'a self,
        release: Release<'a>,
        actor: ActingSession,
        labels: &'a LabelStore,
        relations: &BTreeSet<RelationId>,
    ) -> HostResult<Option<States<'a>>> {
        let plan = release.plan.executable();
        let states = relations.iter().copied();
        let relations: BTreeSet<_> = states.filter(|&r| caller(plan, r).is_some()).collect();
        if relations.is_empty() {
            return Ok(None);
        }
        // As the release of a row decides who may read it.
        let policy = release.policy;
        let mut dictionary = LabelDictionary::new();
        dictionary.advance_positions(policy.position)?;
        dictionary.install_exchange(checked(exchange_records(plan, policy.policy_space))?);
        let (session, display) = checked(policy.session(release.session, 0, &dictionary))?;
        Ok(Some(States {
            identity: self.identity.as_ref().ok_or("Missing identity")?,
            roots: &self.roots,
            release,
            session,
            display,
            labels,
            dictionary: RefCell::new(dictionary),
            classes: Default::default(),
            actor,
            relations,
        }))
    }
}

impl States<'_> {
    /// The row that the page gets for a stored one. A state becomes what the
    /// call reads as, under the identifier that the page looks for. There is
    /// none for the state of an earlier form of the call, or for one that the
    /// reader may not know of. A result that they may not read is left out.
    pub fn held(&self, stored: ConfirmedRow) -> Option<ConfirmedRow> {
        if caller(self.release.plan.executable(), stored.relation).is_none() {
            return Some(stored);
        }
        self.released(self.place(&stored)?, &stored)
    }

    /// The identifier under which the page looks for a stored state.
    fn place(&self, ConfirmedRow { relation, row }: &ConfirmedRow) -> Option<Id> {
        let (site, scope) = caller(self.release.plan.executable(), *relation)?;
        let instance = Id::from_bytes(self.release.policy.instance);
        let calling = Id::from_bytes(row.owner);
        let user = (scope == Scope::PerUser).then(|| self.session.principal_key());
        let made_by = |owner| {
            let id = issues::keyless_marker(self.identity, instance, site, owner, user);
            *id.as_bytes() == row.id
        };
        // A plan makes few calls outside a list.
        let owner = if made_by(Some(calling)) {
            calling
        } else if made_by(None) {
            instance
        } else {
            return None;
        };
        Some(issues::held(RuleId(relation.0), owner))
    }

    fn released(&self, id: Id, stored: &ConfirmedRow) -> Option<ConfirmedRow> {
        let ConfirmedRow { relation, row } = stored;
        let Classes {
            existence,
            output: class,
        } = classes(row);
        if !self.readable(existence) {
            return None;
        }
        let output = (row.fields.get(&OUTPUT).cloned())
            .filter(|_| row.reference_labels.is_empty() && self.readable(class));
        // The version of the stored row would say that it was written again.
        Some(ConfirmedRow {
            relation: *relation,
            row: Row {
                id: *id.as_bytes(),
                partition: row.partition,
                owner: row.owner,
                labels: RowLabels {
                    existence,
                    ..Default::default()
                },
                field_labels: output.iter().map(|_| (OUTPUT, class)).collect(),
                fields: output.into_iter().map(|value| (OUTPUT, value)).collect(),
                ..Default::default()
            },
        })
    }

    /// Adds the edit for a stored state that has changed, where the page has a
    /// place for it.
    pub fn change(
        &self,
        stored: &ConfirmedRow,
        page: &Recipient,
        sub: u32,
        edits: &mut Vec<client::RowEdit>,
    ) {
        let Some(id) = self.place(stored) else {
            return;
        };
        let old = page.confirmed(sub, id.as_bytes());
        match self.released(id, stored) {
            Some(new) if old.is_none_or(|old| old.row != new.row) => {
                edits.push(client::RowEdit::Put(Box::new(new)));
            }
            None if old.is_some() => edits.push(client::RowEdit::Remove {
                relation: stored.relation,
                id: *id.as_bytes(),
            }),
            _ => {}
        }
    }

    /// Adds the edits that bring all states of the page `sub` up to date.
    pub fn update(
        &self,
        root: &image::Root,
        viewer: &Reader,
        page: &Recipient,
        sub: u32,
        edits: &mut Vec<client::RowEdit>,
    ) -> HostResult<()> {
        let plan = self.release.plan.executable();
        let stored = world::rows(root, plan, viewer.clone(), self.relations.iter().copied())?;
        let mut held: BTreeMap<_, _> = (stored.into_iter())
            .filter_map(|row| self.held(row))
            .map(|row| (row.row.id, row))
            .collect();
        for old in page.confirmed_rows(sub) {
            if !self.relations.contains(&old.relation) {
                continue;
            }
            match held.remove(&old.row.id) {
                Some(row) if row.row == old.row => {}
                Some(row) => edits.push(client::RowEdit::Put(Box::new(row))),
                None => edits.push(client::RowEdit::Remove {
                    relation: old.relation,
                    id: old.row.id,
                }),
            }
        }
        edits.extend(
            held.into_values()
                .map(|row| client::RowEdit::Put(Box::new(row))),
        );
        Ok(())
    }

    /// Whether a page that returns holds what its reader now gets of the state
    /// `row`. A state that they may not know of does not count. An earlier
    /// session can have had a limit that left out what is not public.
    pub fn returns(&self, row: &Row, same_session: bool) -> HostResult<bool> {
        let Classes { existence, output } = classes(row);
        if !self.readable(existence) {
            return Ok(true);
        }
        if !self.readable(output) {
            return Ok(false);
        }
        for class in [existence, output].into_iter().filter(|&id| id != 0) {
            let label = portable_class(self.labels, class)?;
            if !same_session && !label.confidentiality.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn readable(&self, class: u32) -> bool {
        if class == 0 {
            return true;
        }
        let known = self.classes.borrow().get(&class).copied();
        known.unwrap_or_else(|| {
            let within = (self.roots)
                .check_local(self.actor, self.labels, std::iter::once(class))
                .is_ok();
            let readable = within && self.cleared(class).unwrap_or(false);
            self.classes.borrow_mut().insert(class, readable);
            readable
        })
    }

    fn cleared(&self, class: u32) -> HostResult<bool> {
        let mut dictionary = self.dictionary.borrow_mut();
        let label = dictionary.intern(portable_class(self.labels, class)?)?;
        for clearance in [self.session.clearance(), &self.display] {
            if !dictionary.can_access_id(clearance, &label)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_of_limit_or_grant_refreshes_the_states_of_calls() {
        let before = BrowserPolicy::default();
        let mut after = before.clone();
        assert!(same_access(&before, &after));
        after.access.limit = Some(vec![vec![Atom::User("Ada".into())]]);
        assert!(!same_access(&before, &after));
        after.access.limit = None;
        after.access.granted = Some(commonfabric_core_exec::cfc::Granted {
            facts: vec![Atom::User("Ben".into())],
            limit: None,
        });
        assert!(!same_access(&before, &after));
        let granted = after.clone();
        after.access.granted.as_mut().unwrap().limit = Some(vec![]);
        assert!(!same_access(&granted, &after));
    }

    /// The state of a call in a list has the calling row as its owner, so only
    /// its fields tell whose it is.
    #[test]
    fn a_state_belongs_to_the_instance_and_the_person_that_it_names() {
        let (ada, ben) = (PrincipalId([1; 32]), PrincipalId([2; 32]));
        let state = |instance: [u8; 32], person: PrincipalId, scope| {
            let mut row = Row {
                owner: [9; 32],
                partition: match scope {
                    Scope::PerSpace => 0,
                    _ => partition(person),
                },
                ..Default::default()
            };
            row.fields
                .insert(INSTANCE, Stored::Bytes(instance.to_vec()));
            row.fields.insert(ACTOR, Stored::Bytes(person.0.to_vec()));
            row
        };
        for (scope, others) in [(Scope::PerSpace, true), (Scope::PerUser, false)] {
            let row = state([7; 32], ada, scope);
            assert!(belongs(scope, &row, &[7; 32], ada));
            assert_eq!(belongs(scope, &row, &[7; 32], ben), others);
            assert!(!belongs(scope, &row, &[8; 32], ada));
        }
        let mut row = state([7; 32], ada, Scope::PerSpace);
        row.fields.clear();
        assert!(!belongs(Scope::PerSpace, &row, &[7; 32], ada));
    }
}
