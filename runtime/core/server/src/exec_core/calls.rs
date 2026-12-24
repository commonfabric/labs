//! The states of the `once` and `agent` calls that a page shows (LANG-136).
use super::*;
use commonfabric_core_exec::issues;
use commonfabric_core_kernel::Clearance;
use commonfabric_core_store::image::{Row, RowLabels};

/// The field of a state that holds what the call reads as.
const OUTPUT: u32 = 11;

/// The relations that hold the states of the calls that `view` reads. Its plan
/// does not list them among the inputs of the view.
pub(super) fn read_by(plan: &ExecutablePlan, view: ViewId) -> BTreeSet<RelationId> {
    let query = &plan.queries[&plan.views[&view].query];
    issues::markers(plan, query.dependencies(plan).functions).unwrap_or_else(|| {
        let rules = plan.rules.keys().map(|id| RelationId(id.0));
        rules.filter(|&id| caller(plan, id).is_some()).collect()
    })
}

/// Whether `view` reads a call with a key. Only the server then knows which
/// state is the current one.
pub(super) fn keyed(plan: &ExecutablePlan, view: ViewId) -> bool {
    let query = &plan.queries[&plan.views[&view].query];
    issues::keyless(plan, query.dependencies(plan).functions) != Some(true)
}

/// Where the call whose states `relation` holds is made, and in which scope.
pub(super) fn caller(plan: &ExecutablePlan, relation: RelationId) -> Option<(SiteId, Scope)> {
    match plan.rules.get(&RuleId(relation.0))?.principal {
        RulePrincipal::Writer { site, scope, .. } => Some((site, scope)),
        _ => None,
    }
}

/// What a page may hold of the states of its calls.
pub(super) struct States<'a> {
    release: Release<'a>,
    identity: &'a SpaceIdentity,
    session: commonfabric_core_exec::cfc::Session,
    display: Clearance,
    labels: &'a LabelStore,
    roots: &'a roots::Roots,
    actor: ActingSession,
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
        if !relations.iter().any(|&r| caller(plan, r).is_some()) {
            return Ok(None);
        }
        let dictionary = labels.dictionary();
        let session = release.policy.session(release.session, 0, dictionary);
        let (session, display) = checked(session)?;
        Ok(Some(States {
            identity: self.identity.as_ref().ok_or("Missing identity")?,
            roots: &self.roots,
            release,
            session,
            display,
            labels,
            actor,
        }))
    }
}

impl States<'_> {
    /// The row that the page gets for a stored one. A state becomes what the
    /// call reads as, under the identifier that the page looks for. There is
    /// none for the state of an earlier form of the call, or for one that the
    /// reader may not know of. A result that they may not read is left out.
    pub fn held(&self, stored: ConfirmedRow) -> Option<ConfirmedRow> {
        let ConfirmedRow { relation, row } = &stored;
        let Some((site, scope)) = caller(self.release.plan.executable(), *relation) else {
            return Some(stored);
        };
        let instance = Id::from_bytes(self.release.policy.instance);
        let calling = Id::from_bytes(row.owner);
        let user = (scope == Scope::PerUser).then(|| self.session.principal_key());
        let key = Value::Text("".into());
        let made_by = |owner| {
            issues::marker(self.identity, instance, site, owner, user, &key)
                .is_ok_and(|id| *id.as_bytes() == row.id)
        };
        let owner = if made_by(None) {
            instance
        } else if made_by(Some(calling)) {
            calling
        } else {
            return None;
        };
        if !self.readable(row.labels.existence) {
            return None;
        }
        // The call reads the label of its output and that of the state's
        // existence, and no other of the row.
        let class = *(row.field_labels.get(&OUTPUT)).unwrap_or(&row.labels.derived);
        let output = (row.fields.get(&OUTPUT).cloned())
            .filter(|_| row.reference_labels.is_empty() && self.readable(class));
        Some(ConfirmedRow {
            relation: *relation,
            row: Row {
                id: *issues::held(RuleId(relation.0), owner).as_bytes(),
                partition: row.partition,
                owner: row.owner,
                labels: RowLabels {
                    existence: row.labels.existence,
                    ..Default::default()
                },
                version: row.version,
                field_labels: output.iter().map(|_| (OUTPUT, class)).collect(),
                fields: output.into_iter().map(|value| (OUTPUT, value)).collect(),
                ..Default::default()
            },
        })
    }

    fn readable(&self, class: u32) -> bool {
        class == 0
            || (self.roots)
                .check_local(self.actor, self.labels, std::iter::once(class))
                .is_ok()
                && self.labels.class_shape(class).is_some_and(|shape| {
                    self.session.clearance().allows(shape) && self.display.allows(shape)
                })
    }
}
