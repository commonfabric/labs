//! Binds a client's signed publication to the compile held by the writer.
//! The identity adapter expands in the native host, as in verify_publication!.

use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash};
use commonfabric_core_store::space::follow::{Material, RecordedStatement};

use super::*;
use crate::space_instance::AdminError;
use crate::upgrade::follow::{Difference, reach};

/// Owner-only inputs to the client's release statement. The client chooses
/// the base and whether to offer the bundle.
pub struct Candidate {
    pub saved: crate::space_instance::Saved,
    pub lock: Hash,
    pub subplans: Vec<Hash>,
    pub difference: Difference,
}

/// A replacement release resolved by the host from the verified, live
/// publication at the named source, publisher and release number.
pub struct ReplacementPlan<'a> {
    pub target: Target,
    pub number: u64,
    pub plan: &'a ExecutablePlan,
}

/// Facts extracted at the native identity boundary.
#[doc(hidden)]
pub struct StatementFacts {
    pub verb: Verb,
    pub lineage: Hash,
    pub revision: Option<u64>,
    pub replacement: Option<(Target, u64)>,
}

impl SpaceInstance {
    /// Returns the running compile and its change in reach relative to
    /// the newest release, including when another control followed it.
    pub fn release_candidate(
        &self,
        actor: PrincipalId,
        lineage: LineageId,
    ) -> Result<Candidate, AdminError> {
        self.owner(actor)?;
        let saved = self.admin.current(lineage).ok_or(ReasonClass::NotFound)?;
        let (lock, subplans) = self.save_files(actor, saved)?;
        let previous = self
            .store
            .list_publications()?
            .into_iter()
            .find(|p| p.lineage == lineage.0);
        let before = match previous {
            Some(p) => reach(&self.plan(p.plan)?).map_err(Error::from)?,
            None => Default::default(),
        };
        let next = reach(&self.plan(saved.plan_hash)?).map_err(Error::from)?;
        Ok(Candidate {
            saved,
            lock: content_hash(&lock),
            subplans,
            difference: before.difference(&next),
        })
    }

    /// Adapter for submit_publication!. The store verifies the chain,
    /// signature, continuity and material in the settling transaction.
    #[doc(hidden)]
    pub fn publication_event(
        &mut self,
        event: Event<'_>,
        verb: Verb,
        digest: Hash,
        facts: Option<StatementFacts>,
        replacement: Option<ReplacementPlan<'_>>,
        append: impl FnOnce(
            &SpaceTransaction<'_, '_>,
            Material<'_>,
            &[RecordedStatement],
        ) -> binding::Result<()>,
    ) -> binding::Result<Outcome> {
        if !matches!(
            verb,
            Verb::Publish | Verb::Retract | Verb::Deprecate | Verb::HandOver
        ) {
            return Err(Error::Format("Expected publishing verb"));
        }
        let call = match self.start(event, verb, digest)? {
            Start::Settled(out) => return Ok(out),
            Start::Fresh(call) => *call,
        };
        let Some(facts) = facts.filter(|f| f.verb == verb) else {
            return self.refuse_follow(&call, ReasonClass::Guard);
        };
        let prior = if verb == Verb::Retract {
            self.store.list_release_statements(facts.lineage)?
        } else {
            vec![]
        };
        let running;
        let lock;
        let material = if verb == Verb::Publish {
            let Some(saved) = self
                .admin
                .current(LineageId(facts.lineage))
                .filter(|s| Some(s.revision) == facts.revision)
            else {
                return self.refuse_follow(&call, ReasonClass::Guard);
            };
            let files = self.save_files(event.session.principal, saved);
            let imports;
            (lock, imports) = match files {
                Ok(files) => files,
                Err(AdminError::Store(Error::Format(_))) => {
                    return self.refuse_follow(&call, ReasonClass::Guard);
                }
                Err(AdminError::Store(e)) => return Err(e),
                Err(_) => return self.refuse_follow(&call, ReasonClass::Guard),
            };
            running = std::iter::once(saved.plan_hash)
                .chain(imports.into_iter().map(PlanHash))
                .collect::<Vec<_>>();
            Material::Release {
                running: &running,
                lock: &lock,
            }
        } else if let Some(target) = facts.replacement {
            let Some(next) = replacement.filter(|r| (r.target, r.number) == target) else {
                return self.refuse_follow(&call, ReasonClass::Guard);
            };
            Material::Replacement(next.plan)
        } else {
            Material::None
        };
        self.settle(call, |tx, _| match append(tx, material, &prior) {
            Ok(()) => Ok(Value::Unit),
            Err(Error::Format(_)) => Err(Failure::Refused(ReasonClass::Guard)),
            Err(error) => Err(error.into()),
        })
    }
}

/// Decodes the release for its verb. The store verifies the signature and
/// publisher against the owner who submitted it. A device signature also
/// needs the source's current decision about the signing chain.
#[macro_export]
macro_rules! submit_publication {
    ($space:expr, $event:expr, $verb:expr, $bytes:expr, $audience:expr, $replacement:expr $(, admit = $admit:expr)? $(,)?) => {{
        use commonfabric_core_identity::releases::{Action, SignedStatement, Statement};
        use $crate::space_instance::{PrincipalId, following::{Audience, StatementFacts, Target, Verb as PublicationVerb}};
        let bytes: &[u8] = $bytes;
        let audience: Option<Audience> = $audience;
        let signed = SignedStatement::decode(bytes).ok();
        let facts = signed.as_ref().and_then(|s| {
            let Statement::Publication(p) = &s.statement else { return None };
            if !(p.chain.is_empty() $(|| ($admit)(p))?) {
                return None;
            }
            let mut revision = None;
            let mut replacement = None;
            let verb = match &p.action {
                Action::Release { revision: r, .. } => {
                    revision = Some(*r);
                    PublicationVerb::Publish
                }
                Action::Retract { .. } => PublicationVerb::Retract,
                Action::Deprecate { replacement: pointer, .. } => {
                    if let Some(r) = pointer && let Some(m) = &r.map {
                        replacement = Some((Target {
                            lineage: r.lineage,
                            source_space: r.source_space.digest(),
                            publisher: PrincipalId(m.publisher.digest()),
                        }, m.number));
                    }
                    PublicationVerb::Deprecate
                }
                Action::HandOver { .. } => PublicationVerb::HandOver,
            };
            Some(StatementFacts {
                verb,
                lineage: p.lineage,
                revision,
                replacement,
            })
        });
        $space.publication_event($event, $verb,
            commonfabric_core_ir::bundle::content_hash(bytes), facts, $replacement, |tx, material, prior| {
                let proof = signed.as_ref().expect("Checked publication facts");
                if let Statement::Publication(p) = &proof.statement
                    && let Action::Retract {target,..} = p.action {
                    for old in prior {
                        if let Ok(record) = SignedStatement::decode_stored(&old.bytes)
                            && let Statement::Publication(previous) = record.statement
                            && matches!(previous.action,Action::Retract {target:n,..} if n == target) {
                            return Err(commonfabric_core_store::binding::Error::Format("Already retracted"));
                        }
                    }
                }
                match audience {
                    Some(a) => tx.publish_lineage(a, proof, material),
                    None => tx.record_release_statement(proof, material),
                }
            })
    }};
}
