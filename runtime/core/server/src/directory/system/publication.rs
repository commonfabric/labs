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

use super::{HOME_ROOT, PROFILE_ROOT, PROPOSALS, Pattern};
use crate::{
    HostResult,
    directory::{Directory, create::checkpoint},
    lifecycle::now,
};

pub(crate) fn publish(directory: &Directory, key: &SigningKey) -> HostResult<()> {
    publish_patterns(directory, key, &[&HOME_ROOT, &PROPOSALS, &PROFILE_ROOT])
}

/// Publishes each pattern whose plan differs from its last release. Then the
/// directory recognizes every release of the Proposals pattern. A second call
/// adds none to them.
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
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(key)?;
    if !matches!(
        directory.create(session.principal, &genesis)?,
        CreateResult::Created { .. }
    ) {
        return Err("Cannot open the deployment publication space".into());
    }
    let dir = &directory.shared;
    let mut turn = dir.available(id).map_err(|_| "Publication space busy")?;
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
    let proposals = PROPOSALS.plan.header.lineage;
    if patterns.iter().any(|p| p.plan.header.lineage == proposals) {
        dir.policy.supplied.load(&live.core, session.principal)?;
    }
    checkpoint(&dir.space_root(id), id, live.core.store())?;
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
        Default::default(),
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
/// what it cannot check. A Home can have its own copy of the same plan.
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
        "Proposals release 3 refuses proposals and decisions: ",
    ];
    assert_eq!(lines.len(), expected.len(), "{lines:?}");
    for (line, expected) in lines.iter().zip(expected) {
        assert!(line.starts_with(expected), "{line}");
    }
    let policy = &dir.shared.policy;
    assert!(!policy.supplied.contains(statement.hash()));
    for (pattern, verbs, delegate) in [
        (plan, false, false),
        (lock, true, false),
        (intact, true, true),
        (&*PROPOSALS, true, true),
    ] {
        let release = policy.supplied.proposals(pattern.hash()).unwrap();
        let propose = verbs.then(|| pattern.verb("propose"));
        assert_eq!(release.propose, propose);
        assert_eq!(release.view.is_some(), verbs);
        assert_eq!(release.delegate.is_some(), delegate);
        for name in ["approve", "reject", "expire"] {
            let verb = VerbId(pattern.verb(name));
            assert_eq!(policy.reviews(pattern.hash(), verb), verbs, "{name}");
        }
    }
}

#[tokio::test]
async fn startup_applies_declared_system_lock_edits_and_reports_diagnostics() {
    use commonfabric_core_compiler::lock::Edits as LockEdits;
    use std::collections::BTreeMap;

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
        let err = publish_patterns(&dir, &key, &[&v2_without_edits])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("PLAN-11") && err.contains("handlers"),
            "expected PLAN-11 handler diagnostic, got: {err}"
        );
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
