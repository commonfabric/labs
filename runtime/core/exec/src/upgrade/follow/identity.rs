//! The server links the native identity service. These adapters expand at
//! that boundary and use the single FOLLOW-8 verifier and envelope codec.

/// Checks a complete source snapshot in commit order, including controls.
/// The executor compares the authenticated head with the follow at each use.
#[macro_export]
macro_rules! verify_publication {
    ($records:expr) => {{
        use commonfabric_core_identity::releases::{
            Action, SignedStatement, Statement, verify_statement,
        };
        use $crate::upgrade::follow::{Declaration, Publication, PublicationEntry};
        (|| -> Option<Publication> {
            let mut previous = None;
            let mut entries = Vec::new();
            for record in $records {
                let signed = SignedStatement::decode(&record.bytes).ok()?;
                let Statement::Publication(p) = &signed.statement else {
                    return None;
                };
                let time = u64::try_from(record.recorded_at_ms).ok()?;
                if verify_statement(&signed, previous.as_ref(), &p.publisher, time).is_err() {
                    if commonfabric_core_identity::releases::signed_old_style(&signed) {
                        commonfabric_core_identity::warn_old_style("a stored release statement");
                    }
                    return None;
                }
                let declaration = match &p.action {
                    Action::Release {
                        plan,
                        base,
                        lock,
                        subplans,
                        bundle,
                        ..
                    } => Declaration::Release {
                        plan: *plan,
                        base: *base,
                        lock: *lock,
                        subplans: subplans.clone(),
                        bundle: *bundle,
                    },
                    Action::Retract { target, .. } => Declaration::Retract(*target),
                    Action::Deprecate {
                        replacement: Some(r),
                        ..
                    } if r.map.is_some() => {
                        let m = r.map.as_ref()?;
                        Declaration::Replacement {
                            source: r.source_space.digest(),
                            lineage: r.lineage,
                            publisher: m.publisher.digest(),
                            number: m.number,
                            sinks: m.sinks.clone(),
                            verbs: m.verbs.clone(),
                        }
                    }
                    _ => Declaration::Control,
                };
                entries.push(PublicationEntry {
                    source: p.source_space.digest(),
                    lineage: p.lineage,
                    publisher: p.publisher.digest(),
                    next: p.next_publisher().digest(),
                    number: p.number,
                    digest: signed.digest().ok()?,
                    time,
                    declaration,
                });
                previous = Some(signed);
            }
            Publication::from_verified(entries)
        })()
    }};
}

/// Derives the complete FOLLOW-29 statement for signing and inspection.
#[macro_export]
macro_rules! follow_upgrade_statement {
    ($admission:expr, $server:expr, $position:expr) => {{
        use commonfabric_core_identity::{
            MlDsa65Did as Did,
            releases::{Statement, UpgradeRecord},
        };
        let event: &$crate::upgrade::follow::Admission = $admission;
        let server: &Did = $server;
        let follow = event.follow();
        Statement::Upgrade(UpgradeRecord {
            server: server.clone(),
            space: Did::from_digest(event.space()),
            lineage: follow.target.lineage,
            number: event.number(),
            follow_id: follow.follow_id,
            owner: Did::from_digest(event.actor().0),
            publisher: Did::from_digest(follow.target.publisher.0),
            release_digest: event.digest(),
            prior_plan: event.prior().0,
            new_plan: event.plan().0,
            reach: event.reach().encode(),
            difference: event.difference().encode(),
            position: $position,
        })
    }};
}

/// Checks the server proof and every recorded field against independent
/// admission facts. A valid server signature alone cannot admit a release.
#[macro_export]
macro_rules! verified_follow_record {
    ($admission:expr, $signed:expr, $server:expr, $position:expr) => {{
        use commonfabric_core_identity::releases::{SignedStatement, verify_statement};
        let signed: &SignedStatement = $signed;
        let event: &$crate::upgrade::follow::Admission = $admission;
        let server = $server;
        if verify_statement(signed, None, server, 0).is_ok()
            && signed.statement == $crate::follow_upgrade_statement!(event, server, $position)
        {
            signed
                .digest()
                .ok()
                .map(|digest| $crate::upgrade::follow::VerifiedRecord::from_verified(event, digest))
        } else {
            if commonfabric_core_identity::releases::signed_old_style(signed) {
                commonfabric_core_identity::warn_old_style("a stored upgrade record");
            }
            None
        }
    }};
}
