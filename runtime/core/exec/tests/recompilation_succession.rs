//! Native lifecycle and trust tests with the workspace compiler and identity
//! service. A child exits without destructors at the durable cutover.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::path::Path;
#[cfg(test)]
use std::process::Command;

// The executor has no dependency on either native service. Link the host
// against Cargo's selected workspace artifacts, as in server/tests/compile.rs.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn host(dir: &Path) -> PathBuf {
        let output = Command::new(env!("CARGO"))
            .args([
                "build",
                "--locked",
                "--message-format=json",
                "--workspace",
                "--lib",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let program = dir.join("host");
        let mut rustc = Command::new("rustc");
        rustc
            .args([
                "--edition=2024",
                "-Dwarnings",
                "tests/recompilation_succession.rs",
                "-o",
            ])
            .arg(&program);
        for line in output
            .stdout
            .split(|&b| b == b'\n')
            .filter(|s| !s.is_empty())
        {
            let record: serde_json::Value = serde_json::from_slice(line).unwrap();
            let Some(name) = record["target"]["name"].as_str() else {
                continue;
            };
            let Some(file) = record["filenames"][0].as_str() else {
                continue;
            };
            if name.starts_with("commonfabric_core_") && file.ends_with(".rlib") {
                rustc.arg("--extern").arg(format!("{name}={file}"));
                // Cargo lists a library's metadata in `deps`, beside the crates it
                // depends on, and copies its archive elsewhere when asked for it.
                for listed in record["filenames"].as_array().unwrap() {
                    let directory = Path::new(listed.as_str().unwrap()).parent().unwrap();
                    rustc
                        .arg("-L")
                        .arg(format!("dependency={}", directory.display()));
                }
            }
        }
        assert!(rustc.status().unwrap().success());
        program
    }

    fn run(case: &str) {
        let dir = std::env::temp_dir().join(format!("cf-recompile-{}-{case}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let program = host(&dir);
        let status = Command::new(&program).arg(case).arg(&dir).status().unwrap();
        assert!(status.success());
        if case == "life" {
            assert!(
                Command::new(&program)
                    .arg("recover")
                    .arg(&dir)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn t_life_15_recompilation() {
        run("life");
    }

    #[test]
    fn t_label_32_endorsed_actions() {
        run("trust");
    }
}

#[cfg(not(test))]
fn main() {
    let args: Vec<_> = std::env::args().collect();
    native::run(&args[1], Path::new(&args[2]));
}

#[cfg(not(test))]
mod native {
    use super::Path;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
    };
    use commonfabric_core_exec::{
        instances::{Creation, Field, Shape},
        pattern_refs::pattern,
        space_instance::{SpaceMessageKind, admits_message, role},
        upgrade::{Error, UpgradeEngine, UpgradeEvent, UpgradeSpace, succession::*},
    };
    use commonfabric_core_identity::{PublicKey, SigningKey};
    use commonfabric_core_ir::{identity::Id, plan::*};
    use commonfabric_core_kernel::succession::SuccessionSettings;
    use commonfabric_core_server::plans::ReviewCrypto as Host;
    use commonfabric_core_store::{
        binding::{Row, SourceFiles, SourcePlan, Store},
        events::PrincipalId,
        instances::{Instance, Labeled, Link, Source},
        log::{EventOutcome, read_batch},
        members::{Role, Subject},
        schema::{Index, RelationKey, Value, key::Kind},
    };
    use commonfabric_core_verify::{upgrade::*, verify_plan};

    const OWNER: PrincipalId = PrincipalId([1; 32]);
    const WRITER: PrincipalId = PrincipalId([2; 32]);
    const SPACE: [u8; 32] = [3; 32];
    const ROW: [u8; 32] = [4; 32];
    const SOURCE: &str = r#"import {pattern,type Default,type PatternState,type PerSpace} from '@commonfabric/pattern-language';
    type State = {count:PerSpace<Default<number,0>>};
    export const Counter=pattern((s:PatternState<State>)=>({doubled:s.count*2}));"#;

    fn compile(files: &SourceFiles, version: u8) -> (ExecutablePlan, PlanLock) {
        let init = files.lock.is_empty();
        let result = compile_in_process(&CompileRequest {
            entry: files.entry.clone(),
            modules: files
                .modules
                .iter()
                .map(|(k, v)| (k.clone(), String::from_utf8(v.clone()).unwrap()))
                .collect(),
            lock: (!init).then(|| PlanLock::parse(str::from_utf8(&files.lock).unwrap()).unwrap()),
            edits: Default::default(),
            lock_mode: if init {
                LockMode::Init
            } else {
                LockMode::Check
            },
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(output),
            ..
        } = result
        else {
            panic!("{result:?}")
        };
        let mut plan = decode_executable(&output.plan_bytes).unwrap();
        // Version 2 is the real compiler output. Other versions allocate
        // different unused type slots without renumbering stored fields.
        if version != 2 {
            plan.types.push(if version == 1 {
                TypeDef::Bool
            } else {
                TypeDef::Int
            });
        }
        (plan, output.updated_lock)
    }

    fn batch(store: &Store) -> u64 {
        store
            .reader()
            .unwrap()
            .read(|s| Ok(s.image_positions()?.batch))
            .unwrap()
    }

    struct Fixture {
        files: SourceFiles,
        lock: PlanLock,
        first: ExecutablePlan,
        key: RelationKey,
        field: u32,
    }

    impl Fixture {
        fn new() -> Self {
            let mut files = SourceFiles {
                entry: "main.ts".into(),
                modules: [("main.ts".into(), SOURCE.as_bytes().to_vec())].into(),
                lock: vec![],
            };
            let (first, lock) = compile(&files, 1);
            files.lock = lock.to_json().unwrap().into_bytes();
            let (&relation, def) = first.relations.iter().next().unwrap();
            let field = def.fields.keys().next().unwrap().0;
            let key = RelationKey {
                lineage: first.header.lineage,
                relation,
            };
            Self {
                files,
                lock,
                first,
                key,
                field,
            }
        }

        fn install(&self, path: &Path, source: bool) {
            let mut store = Store::open(path).unwrap();
            store.prepare_instances().unwrap();
            if source {
                store
                    .install_plans_with_source(
                        &[SourcePlan {
                            plan: &self.first,
                            entry: "main.ts",
                            export: "Counter",
                            debug: None,
                        }],
                        &self.files.record("v1").unwrap(),
                        Some(&self.files),
                    )
                    .unwrap();
            } else {
                store.install_plan(&self.first).unwrap();
            }
            store
                .set_member(Subject::Principal(OWNER), Some(Role::Owner))
                .unwrap();
            store
                .set_member(Subject::Principal(WRITER), Some(Role::Writer))
                .unwrap();
            let lineage = self.key.lineage;
            let id = store.configured_instance(lineage).unwrap();
            let plan = executable_hash(&self.first).unwrap();
            store
                .write(|w| {
                    w.create_instance(
                        Instance {
                            id,
                            plan,
                            lineage,
                            owner: None,
                        },
                        &Default::default(),
                    )?;
                    w.upsert(
                        self.key,
                        &Row {
                            id: ROW,
                            partition: 0,
                            owner: *id.as_bytes(),
                            issuer: None,
                            labels: Default::default(),
                            expiry: None,
                            version: 0,
                            occurrence: None,
                            fields: [(self.field, Value::number(42.0))].into(),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: [(Index::Owner, 0)].into(),
                        },
                    )?;
                    Ok(())
                })
                .unwrap();
            assert_eq!(batch(&store), 0);
        }

        fn check(&self, space: &UpgradeSpace<'_>, expected: PlanHash, position: u64) {
            assert_eq!(space.hash(), expected);
            assert_eq!(executable_hash(space.plan()).unwrap(), expected);
            assert_eq!(batch(space.home()), position);
            let row = space.row(self.key.relation, ROW).unwrap().unwrap();
            assert_eq!(row.fields[&self.field], Value::number(42.0));
            assert_eq!(space.history().len() as u64, position);
        }

        fn recompile(&self, space: &mut UpgradeSpace<'_>, version: u8) -> PlanHash {
            let lock = self.lock.upgrade_snapshot().unwrap();
            let report = space
                .recompile_from_stored_bundle(
                    Recompile {
                        actor: OWNER,
                        ingress: version as u64 * 10,
                        now_ms: 100,
                        lock: &lock,
                        consumers: &[],
                    },
                    |record, files| {
                        assert_eq!(files, &self.files);
                        assert_eq!(
                            record.bundle_hash,
                            self.files.record("v1").unwrap().bundle_hash
                        );
                        Ok((compile(files, version).0, format!("v{version}")))
                    },
                )
                .unwrap();
            let hash = report.succession.successor;
            assert!(report.succession.same_bundle);
            assert_eq!(report.rows_rewritten, 0);
            self.check(space, hash, report.cutover_batch);
            let stored = space.installed().source_bundle(hash).unwrap().unwrap();
            assert_eq!(stored.files.as_ref(), Some(&self.files));
            assert_eq!(stored.compiler_version, format!("v{version}"));
            assert_eq!(stored.export, "Counter");
            hash
        }

        fn change_source(&self, space: &mut UpgradeSpace<'_>) {
            let mut files = self.files.clone();
            files
                .modules
                .insert(files.entry.clone(), SOURCE.replace("*2", "*3").into_bytes());
            let (candidate, lock) = compile(&files, 2);
            let source = files.record("v2").unwrap();
            self.upgrade(
                space,
                &candidate,
                &files,
                &lock,
                UpgradeEvent {
                    actor: OWNER,
                    ingress: 60,
                    now_ms: 101,
                    source: Some(&source),
                },
            );
            assert!(!space.history().last().unwrap().same_bundle);
        }

        fn upgrade(
            &self,
            space: &mut UpgradeSpace<'_>,
            candidate: &ExecutablePlan,
            files: &SourceFiles,
            lock: &PlanLock,
            event: UpgradeEvent<'_>,
        ) {
            let current = space.plan().clone();
            let old = verify_plan(&current).unwrap();
            let new = verify_plan(candidate).unwrap();
            let a = self.lock.upgrade_snapshot().unwrap();
            let b = lock.upgrade_snapshot().unwrap();
            let input = UpgradeCheckInput::new(
                &old,
                &new,
                LockUpgradeInput {
                    current: &a,
                    candidate: &b,
                },
            );
            let engine = UpgradeEngine::begin_with_files(
                space,
                input,
                event,
                Declaration {
                    files,
                    entry: "main.ts",
                    export: "Counter",
                    debug: None,
                },
                Default::default(),
            )
            .unwrap();
            let result = engine.cutover().unwrap();
            self.check(space, result.succession.successor, result.cutover_batch);
        }
    }

    fn life(f: &Fixture, path: &Path) {
        let missing = path.with_extension("missing");
        f.install(&missing, false);
        let lock = f.lock.upgrade_snapshot().unwrap();
        let request = |actor| Recompile {
            actor,
            ingress: 5,
            now_ms: 1,
            lock: &lock,
            consumers: &[],
        };
        let lineage = f.key.lineage;
        let first = executable_hash(&f.first).unwrap();
        {
            let mut store = Store::open(missing).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            assert!(matches!(
                space.recompile_from_stored_bundle(request(OWNER), |_, _| unreachable!()),
                Err(Error::MissingSource)
            ));
            f.check(&space, first, 0);
        }
        f.install(path, true);
        let second = executable_hash(&compile(&f.files, 2).0).unwrap();
        assert_ne!(first, second);
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            f.check(&space, first, 0);
            for actor in [WRITER, PrincipalId([8; 32])] {
                assert!(matches!(
                    space.recompile_from_stored_bundle(request(actor), |_, _| unreachable!()),
                    Err(Error::Unauthorized)
                ));
                f.check(&space, first, 0);
            }
            assert_eq!(f.recompile(&mut space, 2), second);
            let old = space.home().source_bundle(first).unwrap().unwrap();
            let new = space.installed().source_bundle(second).unwrap().unwrap();
            assert_eq!(old.bundle_hash, new.bundle_hash);
            assert_eq!(old.compiler_version, "v1");
        }
        let mut store = Store::open(path).unwrap();
        let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
        f.check(&space, second, 1);
        let chain = space.succession_chain().unwrap();
        assert_eq!(
            chain[0].writer_changes,
            Some(commonfabric_core_store::space::writer_audit::WriterChanges::V1(vec![]))
        );
        assert_eq!(chain[0].replaced, first);
        assert_eq!(chain[0].plan, second);
        assert!(chain[0].same_bundle);
        f.change_source(&mut space);
        std::process::exit(0);
    }

    fn recover(f: &Fixture, path: &Path) {
        let mut store = Store::open(path).unwrap();
        {
            let space = UpgradeSpace::open(&mut store, SPACE, f.key.lineage).unwrap();
            let chain = space.succession_chain().unwrap();
            assert_eq!(chain.len(), 2);
            assert!(chain[0].same_bundle);
            assert_eq!(chain[1].replaced, chain[0].plan);
            assert!(!chain[1].same_bundle);
            assert_ne!(chain[0].bundle_hash, chain[1].bundle_hash);
            f.check(&space, chain[1].plan, 2);
            drop(space);
            // Replay the durable events using the pinned generation artifacts.
            // A compiler change between runs cannot affect replay.
            let replay_path = path.with_extension("replay");
            f.install(&replay_path, true);
            let mut target = Store::open(&replay_path).unwrap();
            let mut replay = UpgradeSpace::open(&mut target, SPACE, f.key.lineage).unwrap();
            for (index, link) in chain.iter().enumerate() {
                assert_eq!(link.batch_position, index as u64 + 1);
                assert_eq!(link.compiler_version.as_deref(), Some("v2"));
                let batch = store
                    .reader()
                    .unwrap()
                    .read(|s| read_batch(s, s.image_positions()?.generation, link.batch_position))
                    .unwrap()
                    .unwrap();
                let event = &batch.events[0];
                assert_eq!(event.plan_hash, replay.hash().0);
                assert_eq!(event.outcome, EventOutcome::Accepted(link.plan.0.to_vec()));
                let generation = Store::open(
                    path.with_extension(format!("upgrade-{:016x}", event.ingress))
                        .join("rows"),
                )
                .unwrap();
                assert_eq!(
                    generation.installation(link.lineage).unwrap(),
                    event.evidence
                );
                let plan = generation.retained_plans().unwrap().pop().unwrap();
                let stored = generation.source_bundle(link.plan).unwrap().unwrap();
                let files = stored.files.unwrap();
                let lock = PlanLock::parse(str::from_utf8(&files.lock).unwrap()).unwrap();
                let source = files.record(stored.compiler_version).unwrap();
                f.upgrade(
                    &mut replay,
                    &plan,
                    &files,
                    &lock,
                    UpgradeEvent {
                        actor: PrincipalId(event.principal),
                        ingress: event.ingress,
                        now_ms: event.admitted_at_ms,
                        source: Some(&source),
                    },
                );
            }
            assert_eq!(replay.succession_chain().unwrap(), chain);
        }
        // DATA-72 admits a writer's instance creation independently of saves.
        let mut store = Store::open(path.with_extension("instances")).unwrap();
        store.prepare_instances().unwrap();
        store
            .set_member(Subject::Principal(OWNER), Some(Role::Owner))
            .unwrap();
        store
            .set_member(Subject::Principal(WRITER), Some(Role::Writer))
            .unwrap();
        let writer = role(store.members(), WRITER, false);
        assert!(admits_message(
            writer,
            SpaceMessageKind::CreateInstance,
            false
        ));
        let identity = store.space_identity().unwrap();
        let verified = verify_plan(&f.first).unwrap();
        let mut reference = pattern(Id::from_bytes(SPACE), &verified).unwrap();
        let installed = reference
            .install(&mut store, |_, _| Ok(encode_executable(&f.first)?))
            .unwrap();
        let verified = installed.verified();
        let provider = store.configured_instance(f.key.lineage).unwrap();
        let shape = Shape {
            fields: [(FieldId(f.field), Field::required(Kind::Number))].into(),
            ..Default::default()
        };
        for (&id, input) in &verified.inputs {
            let source = match input.kind {
                InputKind::Reference { .. } => Source::Reference(Link {
                    instance: *provider.as_bytes(),
                    relation: f.key.relation.0,
                    row: ROW,
                    field: f.field,
                    label: 0,
                    supplier: 0,
                    writable: true,
                }),
                InputKind::Value => Source::Value(Labeled {
                    value: Value::number(1.0),
                    label: 0,
                }),
                _ => unreachable!(),
            };
            reference.bind(id, source, &shape).unwrap();
        }
        store
            .write(|w| {
                reference.instantiate(
                    w,
                    Creation {
                        space: &identity,
                        ingress: 81,
                        site: SiteId([8; 32]),
                        ordinal: 0,
                        owner: None,
                    },
                    |_, _| Ok(&verified),
                )
            })
            .unwrap();
        assert_eq!(batch(&store), 0);
        assert!(store.succession_history(f.key.lineage).unwrap().is_empty());
    }

    /// Returns the signature alone and the key that made it.
    fn signed(key: &SigningKey, bytes: &[u8]) -> (SuccessionSignature, PublicKey) {
        (key.try_sign(bytes).unwrap(), *key.public_key())
    }

    fn sign(root: &PlanEndorsement, key: &SigningKey) -> (SuccessionSignature, PublicKey) {
        signed(
            key,
            &commonfabric_core_identity::cose::to_be_signed(&root.signing_bytes()),
        )
    }

    fn trust(f: &Fixture, path: &Path) {
        let lineage = f.key.lineage;
        let issuer = SigningKey::from_seed(&[7; 32]);
        let delegate = SigningKey::from_seed(&[8; 32]);
        let other = SigningKey::from_seed(&[9; 32]);
        let first = executable_hash(&f.first).unwrap();
        let root = PlanEndorsement {
            lineage,
            plan_hash: first,
            issuer: issuer.did().digest(),
            succession_delegates: [delegate.did().digest()].into(),
        };
        let issuer_only = PlanEndorsement {
            succession_delegates: Default::default(),
            ..root.clone()
        };
        let on = SuccessionSettings {
            successor_trust: true,
        };
        let off = SuccessionSettings::default();
        let action =
            |space: &UpgradeSpace<'_>, requirement: &PlanEndorsement, settings, expected| {
                let result = space.require_endorsement(&Host, requirement, settings);
                if expected {
                    result.unwrap();
                } else {
                    assert!(matches!(result, Err(Error::Unauthorized)), "{result:?}");
                }
            };
        let link = |from, to, key: &SigningKey, lineage| {
            Succession {
                lineage,
                predecessor_plan_hash: from,
                successor_plan_hash: to,
                signer: key.did().digest(),
                bundle_hash: None,
            }
            .sign(|bytes| signed(key, bytes))
            .unwrap()
        };
        let reopen = |check: &dyn Fn(&UpgradeSpace<'_>)| {
            let mut store = Store::open(path).unwrap();
            let space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            check(&space);
        };
        f.install(path, true);
        let second;
        let denied = |space: &UpgradeSpace<'_>| {
            action(space, &root, off, false);
            action(space, &root, on, false);
        };
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            let signature = sign(&root, &issuer);
            assert!(space.endorse(&Host, &issuer_only, &signature).is_err());
            space.endorse(&Host, &root, &signature).unwrap();
            space
                .endorse(&Host, &issuer_only, &sign(&issuer_only, &issuer))
                .unwrap();
            action(&space, &root, off, true);
            second = f.recompile(&mut space, 2);
            // The LIFE-62 fact alone carries no trust, even with the setting on.
            denied(&space);
            let mut bad = link(first, second, &issuer, lineage);
            bad.signature[2222] ^= 1;
            assert!(matches!(
                space.record_succession(&Host, &bad),
                Err(Error::InvalidSignature)
            ));
            assert!(
                space
                    .record_succession(&Host, &link(first, second, &issuer, LineageId([6; 32])))
                    .is_err()
            );
            space
                .record_succession(&Host, &link(first, second, &other, lineage))
                .unwrap();
            denied(&space);
        }
        reopen(&denied);
        let delegated = |space: &UpgradeSpace<'_>| {
            action(space, &root, on, true);
            action(space, &root, off, false);
            action(space, &issuer_only, on, false);
        };
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            space
                .record_succession(&Host, &link(first, second, &delegate, lineage))
                .unwrap();
            delegated(&space);
        }
        reopen(&delegated);
        let direct = PlanEndorsement {
            plan_hash: second,
            ..issuer_only.clone()
        };
        let issued = |space: &UpgradeSpace<'_>| {
            action(space, &issuer_only, on, true);
            action(space, &issuer_only, off, false);
            action(space, &direct, off, true);
        };
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            let mut hop = link(first, second, &issuer, lineage).claim;
            hop.bundle_hash = Some(f.files.record("v1").unwrap().bundle_hash);
            space
                .record_succession(&Host, &hop.sign(|bytes| signed(&issuer, bytes)).unwrap())
                .unwrap();
            action(&space, &direct, off, false);
            space
                .endorse(&Host, &direct, &sign(&direct, &issuer))
                .unwrap();
            issued(&space);
        }
        reopen(&issued);
        let third;
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            third = f.recompile(&mut space, 3);
            assert!(
                space
                    .record_succession(&Host, &link(PlanHash([9; 32]), third, &issuer, lineage))
                    .is_err()
            );
            denied(&space);
        }
        reopen(&denied);
        let chain = |space: &UpgradeSpace<'_>| {
            delegated(space);
            for plan in [first, second, third] {
                assert!(space.endorsement_holds(&Host, &root, plan, on).unwrap());
            }
        };
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            space
                .record_succession(&Host, &link(second, third, &delegate, lineage))
                .unwrap();
            assert!(
                space
                    .revoke_endorsement(
                        &Host,
                        &root,
                        &signed(
                            &other,
                            &commonfabric_core_identity::cose::to_be_signed(
                                &root.revocation_bytes()
                            )
                        )
                    )
                    .is_err()
            );
            chain(&space);
        }
        reopen(&chain);
        let revoked = |space: &UpgradeSpace<'_>| {
            denied(space);
            for plan in [first, second, third] {
                assert!(!space.endorsement_holds(&Host, &root, plan, on).unwrap());
            }
        };
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            space
                .revoke_endorsement(
                    &Host,
                    &root,
                    &signed(
                        &issuer,
                        &commonfabric_core_identity::cose::to_be_signed(&root.revocation_bytes()),
                    ),
                )
                .unwrap();
            revoked(&space);
            space.endorse(&Host, &root, &sign(&root, &issuer)).unwrap();
        }
        reopen(&revoked);
        {
            let mut store = Store::open(path).unwrap();
            let mut space = UpgradeSpace::open(&mut store, SPACE, lineage).unwrap();
            f.change_source(&mut space);
        }
        reopen(&|space| {
            let chain = space.succession_chain().unwrap();
            assert_eq!(
                chain.iter().map(|i| i.same_bundle).collect::<Vec<_>>(),
                [true, true, false]
            );
            revoked(space);
        });
    }

    pub fn run(case: &str, dir: &Path) {
        let f = Fixture::new();
        let path = dir.join("space");
        match case {
            "trust" => trust(&f, &path),
            "life" => life(&f, &path),
            "recover" => recover(&f, &path),
            _ => panic!(),
        }
    }
}
