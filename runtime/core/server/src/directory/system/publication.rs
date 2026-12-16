//! The deployment acts as publisher before the listener opens. Its signed
//! genesis has a stable digest so a restart can resume either publication.

use commonfabric_core_abi::space::{CreateResult, Genesis};
use commonfabric_core_exec::{
    space_instance::{
        PrincipalId, Session,
        following::{Audience, Event, Verb},
    },
    submit_publication,
};
use commonfabric_core_identity::{
    SigningKey,
    releases::{Action, PublicationStatement, SignedStatement, Statement},
};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_store::schema::outcome::Disposition;

use super::{HOME_ROOT, PROPOSALS, Pattern};
use crate::{
    HostResult,
    directory::{Directory, create::checkpoint},
    lifecycle::now,
};

pub(crate) fn publish(directory: &Directory, key: &SigningKey) -> HostResult<()> {
    publish_patterns(directory, key, &[&HOME_ROOT, &PROPOSALS])
}

fn publish_patterns(
    directory: &Directory,
    key: &SigningKey,
    patterns: &[&Pattern],
) -> HostResult<()> {
    let id = key.did().digest();
    let session = Session {
        principal: PrincipalId(id),
        session_signing_key: id,
        acts_for: false,
    };
    let mut genesis = Genesis {
        space_id: id,
        first_owner: id,
        root: None,
        created_at_ms: 0,
        signature: vec![],
    };
    genesis.signature = key.try_sign(&genesis.signing_bytes())?.to_vec();
    if !matches!(
        directory.create(session.principal, &genesis)?,
        CreateResult::Created { .. }
    ) {
        return Err("Cannot open the deployment publication space".into());
    }
    let dir = &directory.shared;
    let mut turn = dir.available(id).ok_or("Publication space busy")?;
    turn.slot.wake(dir, id)?;
    let live = turn.slot.live.as_mut().ok_or("Missing publication space")?;
    for pattern in patterns {
        let lineage = pattern.plan.header.lineage;
        let head = live
            .core
            .publications(session.principal)
            .map_err(|e| format!("Publication lookup failed: {e:?}"))?
            .into_iter()
            .find(|v| v.publication.lineage == lineage.0);
        if let Some(head) = &head
            && (head.publication.publisher != session.principal
                || head.publication.audience != Audience::Everyone)
        {
            return Err("Unexpected system publication authority or audience".into());
        }
        let (request, compiled) = live.compile_system(pattern)?;
        let effective_hash = PlanHash(compiled.plan_hash);
        if head
            .as_ref()
            .is_some_and(|h| h.publication.plan == effective_hash)
        {
            continue;
        }
        // A restart may find a committed save awaiting publication.
        if live
            .core
            .running(lineage)
            .is_none_or(|s| s.plan_hash != effective_hash)
        {
            live.save_system(session, lineage, request, compiled)?;
        }
        let candidate = live
            .core
            .release_candidate(session.principal, lineage)
            .map_err(|e| format!("Missing system release candidate: {e:?}"))?;
        let previous = head
            .as_ref()
            .map(|v| SignedStatement::decode(&v.latest.bytes))
            .transpose()?;
        let signed = Statement::Publication(PublicationStatement {
            publisher: key.did().clone(),
            source_space: key.did().clone(),
            lineage: lineage.0,
            number: head
                .as_ref()
                .map_or(0, |v| v.publication.number)
                .checked_add(1)
                .ok_or("Release overflow")?,
            previous: previous.as_ref().map(SignedStatement::digest).transpose()?,
            chain: vec![],
            action: Action::Release {
                plan: candidate.saved.plan_hash.0,
                subplans: candidate.subplans,
                lock: candidate.lock,
                bundle: Some(candidate.saved.bundle_id.ok_or("Missing system bundle")?),
                revision: candidate.saved.revision,
                base: 0,
                issued_at_ms: 0,
            },
        })
        .sign(key)?;
        let event = Event {
            session,
            key: &signed.digest()?,
            now_ms: now() as i64,
            permitted: true,
        };
        let receipt = submit_publication!(
            live.core,
            event,
            Verb::Publish,
            &signed.encode()?,
            head.is_none().then_some(Audience::Everyone),
            None
        )?;
        if !matches!(receipt.disposition, Disposition::Committed { .. }) {
            return Err(format!("System publication failed: {:?}", receipt.disposition).into());
        }
    }
    checkpoint(&dir.root, id, live.core.store())?;
    drop(turn);
    directory.park_idle(std::time::Duration::ZERO)?;
    Ok(())
}

#[tokio::test]
async fn startup_publishes_only_changed_bundles_and_parks_the_catalog() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[9; 32]);
    let id = key.did().digest();
    let open = || {
        Directory::open(
            root.path(),
            crate::directory::CreationPolicy {
                creators: [(key.did().to_string(), 1)].into(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let modules: Vec<_> = HOME_ROOT
        .request
        .modules
        .iter()
        .map(|(file, text)| (file.as_str(), text.replace("14px", "13px")))
        .collect();
    let earlier = Pattern::compile(
        &modules
            .iter()
            .map(|(file, text)| (*file, text.as_str()))
            .collect::<Vec<_>>(),
        Some(HOME_ROOT.plan.header.lineage.0),
    );
    assert_ne!(earlier.hash(), HOME_ROOT.hash());
    {
        let dir = open();
        publish_patterns(&dir, &key, &[&earlier, &PROPOSALS]).unwrap();
        assert_eq!(dir.open_spaces(), 0);
    }
    let dir = open();
    publish(&dir, &key).unwrap();
    publish(&dir, &key).unwrap();
    assert_eq!(dir.open_spaces(), 0);
    let mut turn = dir.shared.available(id).unwrap();
    turn.slot.wake(&dir.shared, id).unwrap();
    let core = &turn.slot.live.as_ref().unwrap().core;
    let heads = core.publications(PrincipalId(id)).unwrap();
    assert_eq!(heads.len(), 2);
    for (pattern, number) in [(&*HOME_ROOT, 2), (&*PROPOSALS, 1)] {
        let head = &heads
            .iter()
            .find(|h| h.publication.lineage == pattern.plan.header.lineage.0)
            .unwrap()
            .publication;
        assert_eq!(head.plan, pattern.hash());
        assert_eq!(head.number, number);
        assert_eq!(head.audience, Audience::Everyone);
        assert!(
            core.installed_source(head.plan)
                .unwrap()
                .unwrap()
                .files
                .is_some()
        );
    }
}
