//! A handler's changes to its space. The caller's role is the one at
//! admission. The sequence of changes must still leave an owner.
use super::{Members, PrincipalId, Role, Session, SpaceVerb, Subject};
use commonfabric_core_ir::plan::{Attribute, SpaceAction, TemplateDef, TemplateNode};
use commonfabric_core_kernel::trusted::interaction::{Act, ActRefusal};
use commonfabric_core_store::{
    schema::outcome::{Reason, ReasonClass},
    space::{HandlerChange, Permitted, Surface},
};
use std::collections::BTreeMap;

/// Reconstruct the acts in display order. The verifier ties each disclosed
/// access hole to exactly one component inside this control.
pub fn access_acts(
    here: [u8; 32],
    count: impl Fn() -> usize,
    template: &TemplateDef,
    disclosed: &BTreeMap<String, String>,
) -> Option<Vec<Act>> {
    let mut acts = Vec::new();
    let mut pending = vec![&template.root];
    while let Some(node) = pending.pop() {
        let children = match node {
            TemplateNode::Component {
                component,
                properties,
                ..
            } if component.index_key() == b"cf-access" => {
                let field = |name: &[u8]| {
                    let (_, attr) = properties.iter().find(|(k, _)| k.index_key() == name)?;
                    let (Attribute::Hole { hole } | Attribute::Named { hole, .. }) = attr else {
                        return None;
                    };
                    disclosed.get(&hole.0.to_string()).map(String::as_str)
                };
                let Some(act) = field(b"accessAct") else {
                    continue;
                };
                let space = match field(b"accessSpace")? {
                    "here" => here,
                    did => commonfabric_core_identity::parse_mldsa65_did(did).ok()?,
                };
                let subject = || {
                    Some(match field(b"accessSubject")? {
                        "everyone" => Subject::Everyone,
                        did => Subject::Principal(PrincipalId(
                            commonfabric_core_identity::parse_mldsa65_did(did).ok()?,
                        )),
                    })
                };
                let verb = match act {
                    "give" => SpaceVerb::Grant(
                        subject()?,
                        match field(b"accessRole")? {
                            "reader" => Role::Reader,
                            "writer" => Role::Writer,
                            "owner" => Role::Owner,
                            _ => return None,
                        },
                    ),
                    "take" => SpaceVerb::Revoke(subject()?),
                    "delete" => {
                        if field(b"accessMembers")?.parse::<usize>().ok()? != count() {
                            return None;
                        }
                        SpaceVerb::Delete(space)
                    }
                    _ => continue,
                };
                acts.push(Act {
                    space,
                    verb: verb.id() as u32,
                    terms: verb.arguments(),
                });
                continue;
            }
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => children,
            _ => continue,
        };
        pending.extend(children.iter().rev());
    }
    Some(acts)
}

/// A conditional control signs the principal in its active arm. Keep
/// the labels of both the selected value and its presence.
pub fn captured_principal(
    plan: &commonfabric_core_ir::plan::ExecutablePlan,
    function: commonfabric_core_ir::plan::FunctionId,
    row: &crate::eval::OutputRow,
    labels: &mut commonfabric_core_kernel::LabelDictionary,
) -> Option<crate::Datum> {
    let value = row.field(plan.captured_principal(function)?).ok()?;
    // Like OptionalGet, accept a present column stored directly or with a
    // separate presence label. A delivered list row can use the direct form.
    let mut result = match &*value.value {
        crate::Value::Principal(_) => return Some(value.clone()),
        crate::Value::Some(inner) if matches!(&*inner.value, crate::Value::Principal(_)) => {
            inner.clone()
        }
        _ => return None,
    };
    result.label = crate::cfc::observe(labels, &result.label, &value.label).ok()?;
    Some(result)
}

/// Holds proposed roles until the writer commits the entire event.
pub struct HandlerMembership {
    space: [u8; 32],
    home: bool,
    session: Session,
    role: Option<Role>,
    roles: BTreeMap<Subject, Role>,
    deleted: bool,
}

impl HandlerMembership {
    pub fn new(
        space: [u8; 32],
        home: bool,
        members: &Members,
        session: Session,
        role: Option<Role>,
    ) -> Self {
        Self {
            space,
            home,
            session,
            role,
            roles: members
                .snapshot()
                .into_iter()
                .flatten()
                .map(|entry| (entry.member.subject, entry.member.role))
                .collect(),
            deleted: false,
        }
    }

    /// Match each change against exactly one displayed act. A person may
    /// leave without a review, including in a handler that also writes rows.
    pub fn prepare(
        &mut self,
        action: SpaceAction,
        subject: Option<&crate::Datum>,
        shown: &mut Vec<Act>,
        claim: Option<[u8; 32]>,
    ) -> Result<HandlerChange, Reason> {
        let guard = || Reason::new(ReasonClass::Guard);
        if self.deleted {
            return Err(guard());
        }
        let subject = match subject {
            Some(person) => {
                let crate::Value::Principal(principal) = &*person.value else {
                    return Err(Reason::new(ReasonClass::Invalid));
                };
                let did = String::from_utf16(&principal.to_utf16())
                    .map_err(|_| Reason::new(ReasonClass::Invalid))?;
                Subject::Principal(PrincipalId(
                    commonfabric_core_identity::parse_mldsa65_did(&did)
                        .map_err(|_| Reason::new(ReasonClass::Invalid))?,
                ))
            }
            None => Subject::Everyone,
        };
        let verb = match action {
            SpaceAction::GiveReader => SpaceVerb::Grant(subject, Role::Reader),
            SpaceAction::GiveWriter => SpaceVerb::Grant(subject, Role::Writer),
            SpaceAction::GiveOwner => SpaceVerb::Grant(subject, Role::Owner),
            SpaceAction::Take => SpaceVerb::Revoke(subject),
            SpaceAction::Leave => SpaceVerb::Leave,
            SpaceAction::Delete => SpaceVerb::Delete(self.space),
        };

        let change = if verb == SpaceVerb::Leave {
            HandlerChange::Leave
        } else {
            let evidence = || Reason::new(ReasonClass::Evidence);
            let allowed =
                Permitted::check(self.space, verb, self.role, shown).map_err(|e| match e {
                    ActRefusal::Role => {
                        Reason::new(ReasonClass::missing_role(self.role, Role::Owner))
                    }
                    ActRefusal::Evidence => evidence(),
                })?;
            if self.session.acts_for {
                return Err(evidence());
            }
            let terms = verb.arguments();
            let at = shown
                .iter()
                .position(|a| {
                    a.space == self.space && a.verb == verb.id() as u32 && a.terms == terms
                })
                .ok_or_else(evidence)?;
            shown.remove(at);
            HandlerChange::Reviewed(
                allowed,
                commonfabric_core_store::members::Evidence {
                    digest: claim.ok_or_else(evidence)?,
                    surface: Surface::Shell,
                },
            )
        };
        let (_, entry) = super::verbs::transition(
            self.space,
            self.home,
            0,
            self.session,
            verb,
            None,
            |subject| self.roles.get(&subject).copied(),
            |subject| {
                self.roles
                    .iter()
                    .any(|(&other, &role)| other != subject && role == Role::Owner)
            },
        )?;
        if let Some(entry) = entry {
            match entry.after {
                Some(role) => {
                    self.roles.insert(entry.subject, role);
                }
                None => {
                    self.roles.remove(&entry.subject);
                }
            }
        }
        self.deleted = matches!(verb, SpaceVerb::Delete(_));
        Ok(change)
    }
}
