//! The authority of an event that is sent at a time (VIEW-96). No session of
//! the person who set the time has to be open then.

use commonfabric_core_identity::{DelegationId, Kind, MlDsa65Did, Scope};
use serde::{Deserialize, Serialize};

use super::{Policy, Role, Verified};
use crate::protocol::ReasonClass;

/// What is kept of the session that last changed an event or its time. It has
/// no signature, so nobody can open a session with it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Standing {
    /// From the person's own key to the key that opened the session.
    links: Vec<Link>,
    /// The limits of the session, in the encoding of a delegation's scope.
    scope: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Link {
    id: DelegationId,
    issuer: [u8; 32],
    delegate: [u8; 32],
    acts_for: bool,
    expires: Option<u64>,
}

/// What happens to an event when its time comes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Decision {
    Send,
    /// The call reads as this error, and the event is not sent again.
    Refuse(ReasonClass),
    /// The call reads as an error. The event keeps its time and is sent once a
    /// person has changed either.
    Hold,
    /// The revocations cannot be read now, so the event stays due.
    Later,
}

impl Standing {
    pub fn new(session: &Verified) -> Option<Self> {
        let links = session.links.iter().map(|link| Link {
            id: link.id,
            issuer: link.issuer.digest(),
            delegate: link.delegate.digest(),
            acts_for: link.kind == Kind::ActsFor,
            expires: link.expires,
        });
        Some(Self {
            links: links.collect(),
            scope: session.authority.scope.encode().ok()?,
        })
    }

    /// The standing of a person who acts with their own key.
    pub fn own() -> Option<Self> {
        Some(Self {
            links: vec![],
            scope: Scope::ALL.encode().ok()?,
        })
    }

    /// Decides at `now` for a person with `role` in the space. The end of a
    /// device's access ends its sessions and not what the person asked for,
    /// but an agent's delegation has to hold when the event is sent.
    pub fn decide(&self, role: Option<Role>, policy: Option<&Policy>, now: u64) -> Decision {
        if !role.is_some_and(Role::can_write) {
            return Decision::Refuse(ReasonClass::Policy);
        }
        // Without a session, nothing applies narrower limits to the event.
        let unlimited = Scope::decode(&self.scope).is_ok_and(|scope| scope == Scope::ALL);
        let agent = self.links.iter().any(|link| link.acts_for);
        let expired = |link: &Link| link.expires.is_some_and(|end| now >= end);
        if !unlimited || agent && self.links.iter().any(expired) {
            return Decision::Hold;
        }
        for link in &self.links {
            let revoked = policy.and_then(|policy| {
                policy.revocations.revoked(
                    &MlDsa65Did::from_digest(link.issuer),
                    link.id,
                    &MlDsa65Did::from_digest(link.delegate),
                )
            });
            match revoked {
                Some(false) => {}
                Some(true) => return Decision::Hold,
                None => return Decision::Later,
            }
        }
        Decision::Send
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::chain::{Revocations, direct, verify_delegated};
    use commonfabric_core_identity::{Covered, Delegation, SigningKey, Target};
    use commonfabric_core_store::events::PrincipalId;
    use std::sync::Arc;

    const SET: u64 = 1_000;
    const END: u64 = 2_000;

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_seed(&[seed; 32])
    }

    /// The standing of a session that the person with key 1 gave to key 2.
    fn delegated(kind: Kind, scope: Scope, policy: &Policy) -> (Delegation, Standing) {
        let (person, delegate, server) = (key(1), key(2), key(3));
        let link = Delegation::issue(
            &person,
            delegate.did().clone(),
            Some(server.did().clone()),
            kind,
            scope,
            SET,
            Some(END),
        )
        .unwrap();
        let session = verify_delegated(
            delegate.did().clone(),
            *delegate.public_key(),
            &[link.encode().unwrap()],
            None,
            None,
            None,
            None,
            Some(server.did()),
            Some(policy),
            SET,
            [0; 32],
        );
        let session = session.unwrap_or_else(|error| panic!("{error:?}"));
        (link, Standing::new(&session).unwrap())
    }

    #[test]
    fn an_expired_device_keeps_its_times_and_a_revoked_one_does_not() {
        let policy = Policy::local();
        let (link, standing) = delegated(Kind::Represents, Scope::ALL, &policy);
        let decide = |role, now| standing.decide(role, Some(&policy), now);
        assert_eq!(decide(Some(Role::Writer), SET), Decision::Send);
        assert_eq!(decide(Some(Role::Writer), END + 1), Decision::Send);
        for role in [None, Some(Role::Reader)] {
            let refused = Decision::Refuse(ReasonClass::Policy);
            assert_eq!(decide(role, SET), refused);
        }
        let target = Target::Id(link.id);
        policy.revocations.record(&link.issuer, &target).unwrap();
        assert_eq!(decide(Some(Role::Writer), SET), Decision::Hold);
    }

    #[test]
    fn an_agents_delegation_has_to_hold_when_the_event_is_sent() {
        let policy = Policy::local();
        let (_, standing) = delegated(Kind::ActsFor, Scope::ALL, &policy);
        let decide = |now| standing.decide(Some(Role::Owner), Some(&policy), now);
        assert_eq!(decide(END - 1), Decision::Send);
        assert_eq!(decide(END), Decision::Hold);
    }

    #[test]
    fn an_event_of_a_limited_session_is_held() {
        let policy = Policy::local();
        let scope = Scope {
            verbs: Covered::Only(vec![]),
            ..Scope::ALL
        };
        let (_, standing) = delegated(Kind::Represents, scope, &policy);
        let decision = standing.decide(Some(Role::Owner), Some(&policy), SET);
        assert_eq!(decision, Decision::Hold);
    }

    #[test]
    fn an_event_stays_due_while_the_revocations_cannot_be_read() {
        struct Unavailable;
        impl Revocations for Unavailable {
            fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
                None
            }
            fn record(&self, _: &MlDsa65Did, _: &Target) -> crate::HostResult<()> {
                unreachable!()
            }
        }
        let policy = Policy::local();
        let (_, standing) = delegated(Kind::Represents, Scope::ALL, &policy);
        let unavailable = Policy {
            revocations: Arc::new(Unavailable),
            ..policy
        };
        let decision = standing.decide(Some(Role::Owner), Some(&unavailable), SET);
        assert_eq!(decision, Decision::Later);

        // The person's own key needs no delegation.
        let person = PrincipalId(key(1).did().digest());
        let own = direct(person, None, SET, [0; 32]).unwrap_or_else(|error| panic!("{error:?}"));
        let own = Standing::new(&own).unwrap();
        let decision = own.decide(Some(Role::Owner), Some(&unavailable), END + 1);
        assert_eq!(decision, Decision::Send);
    }
}
