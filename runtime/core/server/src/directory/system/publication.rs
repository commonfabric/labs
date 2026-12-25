//! The deployment acts as publisher before the listener opens. Its signed
//! genesis has a stable digest so a restart can resume either publication.

use std::collections::BTreeMap;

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

use super::{HOME_ROOT, PROFILE_ROOT, PROPOSALS, Pattern};
use crate::{
    HostResult,
    auth::log_error,
    directory::{
        Directory,
        create::{Live, checkpoint},
        source::SystemRefusal,
    },
    lifecycle::now,
};

/// The patterns that a start publishes.
pub fn published() -> [&'static Pattern; 3] {
    [&HOME_ROOT, &PROPOSALS, &PROFILE_ROOT]
}

pub(crate) fn publish(directory: &Directory, key: &SigningKey) -> HostResult<()> {
    publish_patterns(directory, key, &published()).map(drop)
}

/// Starts the deployment at `root` with `patterns` in place of the server's
/// own. Returns why a pattern keeps its installed version, by its name.
#[cfg(feature = "measure")]
#[doc(hidden)]
pub fn publish_at(
    root: &std::path::Path,
    key: &SigningKey,
    patterns: &[&Pattern],
) -> HostResult<BTreeMap<String, String>> {
    let policy = crate::directory::CreationPolicy {
        creators: [(key.did().to_string(), 1)].into(),
        ..Default::default()
    };
    let refused = publish_patterns(&Directory::open(root, policy)?, key, patterns)?;
    let reasons = refused.into_iter().map(|(name, r)| (name, r.to_string()));
    Ok(reasons.collect())
}

/// Publishes each pattern whose plan differs from its last release. An update
/// that is refused leaves the installed version in use, and the server starts.
/// Then the directory recognizes every release of the Proposals pattern. A
/// second call adds none to them. Returns the refusals by the pattern's name.
fn publish_patterns(
    directory: &Directory,
    key: &SigningKey,
    patterns: &[&Pattern],
) -> HostResult<BTreeMap<String, SystemRefusal>> {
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
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(key)?;
    let dir = &directory.shared;
    // One turn for everything, because the sweep for idle spaces can take the
    // space as soon as its turn ends.
    let mut turn = dir
        .available(id)
        .map_err(|e| format!("Publication space unavailable: {e}"))?;
    if !matches!(
        dir.create_in_turn(session.principal, &genesis, &mut turn, Vec::new())?,
        CreateResult::Created { .. }
    ) {
        return Err("Cannot open the deployment publication space".into());
    }
    turn.slot.wake(dir, id)?;
    let live = turn.slot.live.as_mut().ok_or("Missing publication space")?;
    let mut refused = BTreeMap::new();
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
        let published = head.as_ref().map(|h| h.publication.plan);
        let running = live.core.running(lineage).map(|s| s.plan_hash);
        let plan = match install(live, session, pattern, &[published, running]) {
            Ok(plan) => plan,
            Err(error) => {
                let refusal = error.downcast_ref::<SystemRefusal>();
                let (Some(running), Some(refusal)) = (running, refusal) else {
                    return Err(error);
                };
                let name = pattern.name();
                let context = format!("{name} was not updated and keeps its installed version");
                log_error(&context, refusal);
                refused.insert(name.to_string(), refusal.clone());
                // A saved version that nobody published stays unpublished.
                published.unwrap_or(running)
            }
        };
        // A restart may find a committed save awaiting publication.
        if published == Some(plan) {
            continue;
        }
        let candidate = live
            .core
            .release_candidate(session.principal, lineage)
            .map_err(|e| format!("Missing system release candidate: {e:?}"))?;
        let previous = head
            .as_ref()
            .map(|v| SignedStatement::decode_stored(&v.latest.bytes))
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
    dir.policy.supplied.refused.get_or_init(|| {
        let rules = refused
            .iter()
            .map(|(name, r)| (name.clone(), r.rule.into()));
        rules.collect()
    });
    let proposals = PROPOSALS.plan.header.lineage;
    if patterns.iter().any(|p| p.plan.header.lineage == proposals) {
        dir.policy.supplied.load(&live.core, session.principal)?;
    }
    checkpoint(&dir.space_root(id), id, live.core.store())?;
    turn.finish_permit()?;
    drop(turn);
    directory.park_idle(std::time::Duration::ZERO)?;
    Ok(refused)
}

/// Saves `pattern` unless its plan is one of `present`, and returns the plan.
fn install(
    live: &mut Live,
    session: Session,
    pattern: &Pattern,
    present: &[Option<PlanHash>],
) -> HostResult<PlanHash> {
    let (request, compiled) = live.compile_system(pattern)?;
    let plan = PlanHash(compiled.plan_hash);
    if !present.contains(&Some(plan)) {
        live.save_system(session, pattern.plan.header.lineage, request, compiled)?;
    }
    Ok(plan)
}

#[test]
fn a_waiting_turn_does_not_stop_the_publication_at_startup() {
    use crate::interconnect::{GateRefusal, GateTable, InterconnectGate, WritePermit};
    use futures_util::future::BoxFuture;
    use std::{
        future::{Future, pending},
        sync::{Arc, Mutex},
        task::{Context, Waker},
    };

    /// Lets `next` wait for the space during each turn that the gate admits.
    #[derive(Default)]
    struct Waiting {
        table: GateTable,
        next: Mutex<Option<BoxFuture<'static, ()>>>,
    }

    impl InterconnectGate for Waiting {
        fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
            self.table.check(space, epoch)
        }

        fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
            self.table.admit_write(space, epoch)
        }

        fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
            if let Some(next) = &mut *self.next.lock().unwrap() {
                let mut context = Context::from_waker(Waker::noop());
                assert!(next.as_mut().poll(&mut context).is_pending());
            }
            self.table.admit_local(space)
        }

        fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
            self.table.changes(space)
        }

        fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
            self.table.drained(space)
        }
    }

    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[9; 32]);
    let id = key.did().digest();
    let policy = crate::directory::CreationPolicy {
        creators: [(key.did().to_string(), 1)].into(),
        ..Default::default()
    };
    let gate = Arc::new(Waiting::default());
    gate.table.open(&crate::auth::did(&id), 1);
    let dir = Directory::gated(root.path(), policy, Some(gate.clone())).unwrap();
    let shared = dir.shared.weak.upgrade().unwrap();
    *gate.next.lock().unwrap() = Some(Box::pin(async move {
        let _turn = shared.projection_turn(id).await;
        pending().await
    }));
    let published = publish_patterns(&dir, &key, &[]);
    assert!(dir.shared.available(id).is_err(), "Nothing waited");
    gate.next.lock().unwrap().take();
    assert!(published.unwrap().is_empty());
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
    let earlier = edited_home(&[("14px", "13px")]);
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
    assert_eq!(heads.len(), 3);
    for (pattern, number) in [(&*HOME_ROOT, 2), (&*PROPOSALS, 1), (&*PROFILE_ROOT, 1)] {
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

/// Compiles the Home pattern with the first text of each edit replaced by the
/// second.
#[cfg(test)]
fn edited_home(edits: &[(&str, &str)]) -> Pattern {
    let mut modules = HOME_ROOT.request.modules.clone();
    for (from, to) in edits {
        let text = modules.values_mut().find(|text| text.contains(from));
        let text = text.unwrap_or_else(|| panic!("{from}"));
        *text = text.replace(from, to);
    }
    let modules: Vec<_> = modules
        .iter()
        .map(|(file, text)| (file.as_str(), text.as_str()))
        .collect();
    Pattern::compile(
        &modules,
        Some(HOME_ROOT.plan.header.lineage.0),
        Default::default(),
    )
}

/// FOLLOW-3. The other patterns are published, the next start refuses the same
/// update again, and a later version that the space accepts replaces the
/// installed one.
#[tokio::test]
async fn startup_keeps_the_installed_version_of_a_pattern_whose_update_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[14; 32]);
    let id = key.did().digest();
    let home = edited_home(&[("14px", "13px")]);
    let proposals = edited(&[("Agent proposals", "Offers")]);
    let looser = edited_home(&[(
        "journal: PerSpace<Private<Default<Journal[], []>>>;",
        "journal: PerSpace<Default<Journal[], []>>;",
    )]);
    let dir = open(root.path(), &key);
    publish_patterns(&dir, &key, &[&home, &proposals]).unwrap();
    assert!(dir.shared.policy.supplied.refused().is_none());
    drop(dir);
    for (bundled, installed, number) in [
        (&looser, &home, 1),
        (&looser, &home, 1),
        (&*HOME_ROOT, &*HOME_ROOT, 2),
    ] {
        let dir = open(root.path(), &key);
        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        publish_patterns(&dir, &key, &[bundled, &PROPOSALS, &PROFILE_ROOT]).unwrap();
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        let supplied = &dir.shared.policy.supplied;
        if number == 1 {
            let expected = "Home was not updated and keeps its installed version: \
                            [upgrade] LoosenedConfidentiality(";
            assert!(
                matches!(&lines[..], [line] if line.starts_with(expected)),
                "{lines:?}"
            );
            let refused = [(home.name().into(), "upgrade".into())].into();
            assert_eq!(supplied.refused(), Some(&refused));
        } else {
            assert_eq!(lines, [""; 0]);
            assert!(supplied.refused().is_none());
        }
        assert!(supplied.contains(proposals.hash()));
        let mut turn = dir.shared.available(id).unwrap();
        turn.slot.wake(&dir.shared, id).unwrap();
        let core = &turn.slot.live.as_ref().unwrap().core;
        let heads = core.publications(PrincipalId(id)).unwrap();
        for (pattern, number) in [(installed, number), (&PROPOSALS, 2), (&PROFILE_ROOT, 1)] {
            let lineage = pattern.plan.header.lineage;
            let head = heads.iter().find(|h| h.publication.lineage == lineage.0);
            let head = &head.unwrap().publication;
            assert_eq!((head.plan, head.number), (pattern.hash(), number));
            assert_eq!(core.running(lineage).unwrap().plan_hash, pattern.hash());
        }
    }
}

/// The bundled Proposals with another name for a handler. This needs an entry in
/// the lock edits, so the version does not replace the bundled one.
#[cfg(test)]
fn renamed() -> Pattern {
    edited(&[
        ("const expire =", "const withdraw ="),
        ("expire: expire(state)", "expire: withdraw(state)"),
    ])
}

/// FOLLOW-3. The deployment's owner can save a version without publishing it,
/// and a refused update does not publish it either. A deployment that stopped
/// between its first save and the release has none yet, and publishes the saved
/// version.
#[tokio::test]
async fn startup_publishes_a_saved_version_only_where_there_is_no_release() {
    let key = SigningKey::from_seed(&[17; 32]);
    let id = key.did().digest();
    let [published, saved] = ["Offers", "Requests"].map(|t| edited(&[("Agent proposals", t)]));
    for (first, expected) in [
        (&[&published, &*PROFILE_ROOT][..], &published),
        (&[&*PROFILE_ROOT][..], &saved),
    ] {
        let root = tempfile::tempdir().unwrap();
        let dir = open(root.path(), &key);
        publish_patterns(&dir, &key, first).unwrap();
        let session = Session {
            principal: PrincipalId(id),
            session_signing_key: id,
            acts_for: false,
        };
        {
            let mut turn = dir.shared.available(id).unwrap();
            turn.slot.wake(&dir.shared, id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            install(live, session, &saved, &[]).unwrap();
        }
        drop(dir);
        let dir = open(root.path(), &key);
        publish_patterns(&dir, &key, &[&renamed()]).unwrap();
        assert!(dir.shared.policy.supplied.refused().is_some());
        let mut turn = dir.shared.available(id).unwrap();
        turn.slot.wake(&dir.shared, id).unwrap();
        let core = &turn.slot.live.as_ref().unwrap().core;
        let lineage = PROPOSALS.plan.header.lineage;
        assert_eq!(core.running(lineage).unwrap().plan_hash, saved.hash());
        let heads = core.publications(PrincipalId(id)).unwrap();
        let head = heads.iter().find(|h| h.publication.lineage == lineage.0);
        let head = &head.unwrap().publication;
        assert_eq!((head.plan, head.number), (expected.hash(), 1));
    }
}

/// Runs `sql` in the publication space of a server that has stopped.
#[cfg(test)]
fn execute(root: &std::path::Path, key: &SigningKey, sql: &str) {
    let space = crate::directory::sharded_path(&root.join("data"), key.did().digest());
    let db = rusqlite::Connection::open(space.join("space.sqlite")).unwrap();
    db.execute_batch(sql).unwrap();
}

/// FOLLOW-3, STORE-83. An update that writes more than a commit may leaves
/// nothing behind. The same start updates the other patterns, and a later start
/// makes the update.
#[tokio::test]
async fn startup_updates_the_other_patterns_where_one_update_is_too_large() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[19; 32]);
    let id = key.did().digest();
    let home = edited_home(&[("14px", "13px")]);
    let proposals = edited(&[("Agent proposals", "Offers")]);
    let dir = open(root.path(), &key);
    publish_patterns(&dir, &key, &[&home, &proposals]).unwrap();
    drop(dir);
    let size = i64::from(commonfabric_core_store::binding::COMMIT_PAGES) * 4096;
    let plan = crate::auth::hex(&HOME_ROOT.hash().0);
    let limit = format!(
        "CREATE TABLE padding(data BLOB);
         CREATE TRIGGER large AFTER INSERT ON plans WHEN NEW.hash = x'{plan}'
         BEGIN INSERT INTO padding VALUES(zeroblob({size})); END"
    );
    execute(root.path(), &key, &limit);
    for (installed, number) in [(&home, 1), (&*HOME_ROOT, 2)] {
        let dir = open(root.path(), &key);
        publish_patterns(&dir, &key, &[&HOME_ROOT, &PROPOSALS]).unwrap();
        let refused = (number == 1).then(|| [(home.name().into(), "commit-pages".into())].into());
        assert_eq!(dir.shared.policy.supplied.refused(), refused.as_ref());
        let mut turn = dir.shared.available(id).unwrap();
        turn.slot.wake(&dir.shared, id).unwrap();
        let core = &turn.slot.live.as_ref().unwrap().core;
        let stored = core.installed_source(HOME_ROOT.hash()).unwrap();
        assert_eq!(stored.is_some(), number == 2);
        let heads = core.publications(PrincipalId(id)).unwrap();
        for (pattern, number) in [(installed, number), (&PROPOSALS, 2)] {
            let lineage = pattern.plan.header.lineage;
            let running = core.running(lineage).unwrap();
            assert_eq!(
                (running.plan_hash, running.revision),
                (pattern.hash(), number)
            );
            let head = heads.iter().find(|h| h.publication.lineage == lineage.0);
            let head = &head.unwrap().publication;
            assert_eq!((head.plan, head.number), (pattern.hash(), number));
        }
        drop(turn);
        drop(dir);
        execute(
            root.path(),
            &key,
            "DROP TRIGGER IF EXISTS large; DROP TABLE IF EXISTS padding",
        );
    }
}

/// FOLLOW-3. A storage error is no refusal, also where a version is installed.
#[tokio::test]
async fn startup_fails_where_the_storage_fails_during_an_update() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[18; 32]);
    let dir = open(root.path(), &key);
    publish_patterns(&dir, &key, &[&PROPOSALS]).unwrap();
    drop(dir);
    execute(
        root.path(),
        &key,
        "CREATE TRIGGER disk BEFORE INSERT ON plans BEGIN SELECT RAISE(ABORT, 'disk'); END",
    );
    let dir = open(root.path(), &key);
    let next = edited(&[("Agent proposals", "Offers")]);
    let error = publish_patterns(&dir, &key, &[&next]).unwrap_err();
    assert!(error.to_string().contains("disk"), "{error}");
    assert!(dir.shared.policy.supplied.refused().is_none());
}

/// FOLLOW-3. Without an installed version there is nothing to keep in use.
#[tokio::test]
async fn startup_fails_where_a_pattern_cannot_be_installed_for_the_first_time() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[15; 32]);
    let mut broken = edited(&[]);
    broken.compiled.plan_hash = [0; 32];
    let dir = open(root.path(), &key);
    let error = publish_patterns(&dir, &key, &[&broken]).unwrap_err();
    assert_eq!(error.to_string(), "[compile] Compiler output mismatch");
    assert!(dir.shared.policy.supplied.refused().is_none());
}

/// Opens the directory of a deployment that signs with `key`.
#[cfg(test)]
fn open(root: &std::path::Path, key: &SigningKey) -> Directory {
    let policy = crate::directory::CreationPolicy {
        creators: [(key.did().to_string(), 1)].into(),
        ..Default::default()
    };
    Directory::open(root, policy).unwrap()
}

/// Compiles the Proposals pattern with the first text of each edit replaced by
/// the second.
#[cfg(test)]
pub(super) fn edited(edits: &[(&str, &str)]) -> Pattern {
    let mut source = super::PROPOSALS_SOURCE.to_string();
    for (from, to) in edits {
        assert!(source.contains(from), "{from}");
        source = source.replace(from, to);
    }
    Pattern::compile(
        &[("main.tsx", &source)],
        Some(PROPOSALS.plan.header.lineage.0),
        Default::default(),
    )
}

/// EFFECT-54. Each release has its own plan hash and may number its exports
/// differently.
#[tokio::test]
async fn startup_recognizes_every_release_of_the_proposals() {
    use commonfabric_core_ir::plan::VerbId;

    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[10; 32]);
    let earlier = [
        ("Agent proposals", "Offers"),
        // The arguments of a verb are numbered in the order of their names.
        (
            "interface Decision {",
            "interface Decision {\n  note: string;",
        ),
        (
            "  {\n    proposalId: string;",
            "  {\n    category: string;\n    proposalId: string;",
        ),
    ]
    .map(|edit| edited(&[edit]));
    let delegates = [1, 1, 2, 1];
    let other = edited(&[("Agent proposals", "Requests")]);
    {
        let dir = open(root.path(), &key);
        for pattern in &earlier {
            publish_patterns(&dir, &key, &[pattern]).unwrap();
        }
    }
    let dir = open(root.path(), &key);
    let policy = &dir.shared.policy;
    // The plan of this server needs no publication.
    assert!(policy.supplied.contains(PROPOSALS.hash()));
    assert!(!policy.supplied.contains(earlier[0].hash()));
    publish(&dir, &key).unwrap();
    for (pattern, delegate) in earlier.iter().chain([&*PROPOSALS]).zip(delegates) {
        let hash = pattern.hash();
        let release = policy.supplied.proposals(hash).unwrap();
        assert_eq!(release.propose, Some(pattern.verb("propose")));
        assert!(!policy.reviews(hash, VerbId(pattern.verb("propose"))));
        let arguments = pattern.compiled.updated_lock.verb_fields();
        assert_eq!(release.delegate, Some(delegate));
        for name in ["approve", "reject", "expire"] {
            assert!(policy.reviews(hash, VerbId(pattern.verb(name))), "{name}");
            let verb = pattern.verb(name);
            let decision = release.decisions.iter().find(|s| s.verb == verb).unwrap();
            assert!(decision.inputs.values().eq(&arguments[&verb]), "{name}");
        }
        let view = commonfabric_core_ir::plan::ViewId(release.view.unwrap());
        let output = &pattern.plan.interface.outputs[&view];
        assert_eq!(output.name.current.index_key(), b"proposals");
    }
    for plan in [other.hash(), HOME_ROOT.hash()] {
        assert!(!policy.supplied.contains(plan));
    }
}

/// EFFECT-54. The lock reserves the numbers of all earlier releases. A verb
/// that returns gets another number, so the server publishes another plan than
/// the one it compiles without a lock.
#[tokio::test]
async fn startup_recognizes_the_plan_that_it_publishes() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[12; 32]);
    let id = key.did().digest();
    let dir = open(root.path(), &key);
    let source = super::PROPOSALS_SOURCE;
    let position = |text: &str| source.find(text).unwrap();
    let handler = &source[position("const approve =")..position("const reject =")];
    let without = edited(&[(handler, ""), ("    approve: approve(state),\n", "")]);
    for pattern in [&*PROPOSALS, &without] {
        publish_patterns(&dir, &key, &[pattern]).unwrap();
    }
    drop(dir);
    let dir = open(root.path(), &key);
    publish(&dir, &key).unwrap();
    let mut turn = dir.shared.available(id).unwrap();
    turn.slot.wake(&dir.shared, id).unwrap();
    let core = &turn.slot.live.as_ref().unwrap().core;
    let lineage = PROPOSALS.plan.header.lineage;
    let hash = core.running(lineage).unwrap().plan_hash;
    assert_ne!(hash, PROPOSALS.hash());
    let bytes = core.executable_bytes(hash).unwrap().unwrap();
    let plan = commonfabric_core_ir::plan::decode_executable(&bytes).unwrap();
    let policy = &dir.shared.policy;
    for (id, verb) in &plan.interface.verbs {
        let proposes = verb.name.current.index_key() == b"propose";
        assert_eq!(policy.reviews(hash, *id), !proposes, "{:?}", verb.name);
    }
    assert!(policy.supplied.proposals(hash).unwrap().delegate.is_some());
}

/// EFFECT-54. The server starts where a part of a release is lost, and refuses
/// every verb of it. A Home can have its own copy of the same plan.
#[tokio::test]
async fn startup_keeps_a_release_that_it_cannot_read() {
    use commonfabric_core_ir::plan::VerbId;

    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[13; 32]);
    let id = key.did().digest();
    let patterns = ["Lost statement", "Lost plan", "Lost lock", "Intact"]
        .map(|title| edited(&[("Agent proposals", title)]));
    let [statement, plan, lock, intact] = &patterns;
    let dir = open(root.path(), &key);
    for pattern in &patterns {
        publish_patterns(&dir, &key, &[pattern]).unwrap();
    }
    drop(dir);
    let file = crate::directory::sharded_path(&root.path().join("data"), id).join("space.sqlite");
    let db = rusqlite::Connection::open(file).unwrap();
    for (change, key) in [
        (
            "UPDATE release_statements SET statement=x'00'
             WHERE lineage=? AND release_number=x'0000000000000001'",
            PROPOSALS.plan.header.lineage.0,
        ),
        ("DELETE FROM plans WHERE hash=?", plan.hash().0),
        ("UPDATE plans SET has_files=0 WHERE hash=?", lock.hash().0),
    ] {
        assert_eq!(db.execute(change, [key]).unwrap(), 1, "{change}");
    }
    drop(db);

    let dir = open(root.path(), &key);
    crate::auth::LOGGED.with_borrow_mut(Vec::clear);
    publish(&dir, &key).unwrap();
    let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
    let expected = [
        "Proposals release statement 1 is not readable: ",
        "Proposals release 2 refuses every verb: ",
        "Proposals release 3 refuses every verb: ",
    ];
    assert_eq!(lines.len(), expected.len(), "{lines:?}");
    for (line, expected) in lines.iter().zip(expected) {
        assert!(line.starts_with(expected), "{line}");
    }
    let policy = &dir.shared.policy;
    assert!(!policy.supplied.contains(statement.hash()));
    for (pattern, complete) in [
        (plan, false),
        (lock, false),
        (intact, true),
        (&*PROPOSALS, true),
    ] {
        let release = policy.supplied.proposals(pattern.hash()).unwrap();
        let propose = complete.then(|| pattern.verb("propose"));
        assert_eq!(release.propose, propose);
        assert_eq!(release.missing().is_none(), complete);
        for name in ["approve", "reject", "expire"] {
            let verb = VerbId(pattern.verb(name));
            assert_eq!(policy.reviews(pattern.hash(), verb), complete, "{name}");
        }
    }
}

#[tokio::test]
async fn startup_applies_declared_system_lock_edits_and_reports_diagnostics() {
    use commonfabric_core_compiler::lock::Edits as LockEdits;

    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_seed(&[11; 32]);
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
    let lineage = [0x42; 32];
    let v1 = Pattern::compile(
        &[(
            "main.tsx",
            r#"
import { type Default, handler, pattern, type PatternState, type PerSpace, UI } from "@commonfabric/pattern-language";
type State = { count: PerSpace<Default<number, 0>> };
const oldInc = handler<void, State>((_, s) => { s.count = s.count + 1; });
export const Counter = pattern((s: PatternState<State>) => ({
  count: s.count,
  inc: oldInc(s),
  [UI]: <button onClick={oldInc(s)}>{s.count}</button>,
}));
"#,
        )],
        Some(lineage),
        BTreeMap::new(),
    );
    let v2_source = r#"
import { type Default, handler, pattern, type PatternState, type PerSpace, UI } from "@commonfabric/pattern-language";
type State = { count: PerSpace<Default<number, 0>> };
const newInc = handler<void, State>((_, s) => { s.count = s.count + 2; });
export const Counter = pattern((s: PatternState<State>) => ({
  count: s.count,
  inc: newInc(s),
  [UI]: <button onClick={newInc(s)}>{s.count}</button>,
}));
"#;
    let v2_without_edits =
        Pattern::compile(&[("main.tsx", v2_source)], Some(lineage), BTreeMap::new());
    let mut edits = BTreeMap::new();
    edits.insert(
        "handlers".into(),
        LockEdits {
            renames: vec![],
            retire: vec!["entry#oldInc".into()],
        },
    );
    let v2_with_edits = Pattern::compile(&[("main.tsx", v2_source)], Some(lineage), edits);
    {
        let dir = open();
        publish_patterns(&dir, &key, &[&v1]).unwrap();
        drop(dir);
        let dir = open();
        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        publish_patterns(&dir, &key, &[&v2_without_edits]).unwrap();
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert!(
            matches!(&lines[..], [line] if line.contains("PLAN-11") && line.contains("handlers")),
            "expected PLAN-11 handler diagnostic, got: {lines:?}"
        );
        let refused = [(v1.name().into(), "compile".into())].into();
        assert_eq!(dir.shared.policy.supplied.refused(), Some(&refused));
    }
    let dir = open();
    publish_patterns(&dir, &key, &[&v2_with_edits]).unwrap();
    // Second publish must skip the already-applied retirement idempotently.
    publish_patterns(&dir, &key, &[&v2_with_edits]).unwrap();
    let mut turn = dir.shared.available(id).unwrap();
    turn.slot.wake(&dir.shared, id).unwrap();
    let core = &turn.slot.live.as_ref().unwrap().core;
    let head = core
        .publications(PrincipalId(id))
        .unwrap()
        .into_iter()
        .find(|h| h.publication.lineage == lineage)
        .unwrap()
        .publication;
    assert_eq!(head.plan, v2_with_edits.hash());
    assert_eq!(head.number, 2);
}
