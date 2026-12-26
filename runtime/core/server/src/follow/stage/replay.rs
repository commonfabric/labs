//! Recovery reads the same input as an automatic event. A retained input
//! alone grants nothing. Only the signed records in the monotone history
//! select a release, in their original commit order.
use super::*;
use crate::source::stored_request;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::space_instance::Saved;
use commonfabric_core_identity::releases::verify_statement;
use commonfabric_core_ir::plan::encode_executable;
use commonfabric_core_kernel::succession::{Evidence, FollowInstallation, SuccessionLink};
use std::path::PathBuf;

pub(super) fn encode(records: &[RecordedStatement], material: &Material) -> HostResult<Vec<u8>> {
    let mut data = b"CF/release/1".to_vec();
    let mut append = |bytes: &[u8]| {
        data.extend((bytes.len() as u64).to_le_bytes());
        data.extend(bytes);
    };
    append(&exchange::encode(records));
    append(&encode_executable(material.plan.verified().executable())?);
    append(&material.lock);
    for (_, bytes) in &material.imports {
        append(bytes);
    }
    if let Some(bundle) = &material.bundle {
        append(&bundle.encode()?);
    }
    Ok(data)
}

fn take<'a>(data: &mut &'a [u8]) -> HostResult<&'a [u8]> {
    let (len, rest) = data
        .split_first_chunk::<8>()
        .ok_or("Missing input length")?;
    let (bytes, rest) = rest
        .split_at_checked(u64::from_le_bytes(*len).try_into()?)
        .ok_or("Truncated release input")?;
    *data = rest;
    Ok(bytes)
}

/// The file of a release under a follow, or of a plan that the host compiled
/// for a space.
fn path(dir: &Shared, owner: Hash, digest: Hash) -> PathBuf {
    let hash = content_hash(&[owner, digest].concat());
    dir.root
        .join("release-inputs")
        .join(crate::auth::hex(&hash))
}

pub(super) fn retain(dir: &Shared, owner: Hash, digest: Hash, input: &[u8]) -> HostResult<()> {
    let file = path(dir, owner, digest);
    std::fs::create_dir_all(file.parent().unwrap())?;
    crate::directory::create::replace(&file, input)
}

fn active(live: &Live, lineage: LineageId) -> HostResult<Option<Follow>> {
    let mut follows = live.core.store().list_follows()?.into_iter();
    Ok(follows.find(|f| f.status == Status::Active && f.target.lineage == lineage.0))
}

/// Whether the space was restored from a backup and still lacks releases that
/// it had installed for `lineage`.
pub(in crate::directory::follow) fn lacks_releases(
    live: &Live,
    lineage: LineageId,
) -> HostResult<bool> {
    let Some(f) = active(live, lineage)?.filter(|f| f.installed_number > 0) else {
        return Ok(false);
    };
    Ok(missing_releases(live, &f)?.is_some())
}

/// Returns the signed history of this follow if its last installation is
/// missing. A restore replays the same records that it checked.
fn missing_releases(live: &Live, follow: &Follow) -> HostResult<Option<Vec<SignedStatement>>> {
    let records = live.core.store().list_upgrade_records(follow.follow_id)?;
    let head = records.last().ok_or("Missing upgrade record")?.digest()?;
    Ok((!api::has_release_link(live.core.store(), head)?).then_some(records))
}

/// One executable can come from different source bundles.
fn recompile_key(plan: Hash, bundle: Hash) -> Hash {
    content_hash(&[plan, bundle].concat())
}

/// Keeps the plan that the host is about to install for a followed lineage
/// (LIFE-90). The record of the next release names it as the replaced plan, so
/// a restore installs it again before that release. Another plan can hold
/// private code, which stays in the space.
pub(in crate::directory::follow) fn retain_recompiled(
    dir: &Shared,
    live: &Live,
    running: Saved,
    source: &StoredSourceBundle,
    compiled: &CompiledPlan,
) -> HostResult<()> {
    let Some(follow) = active(live, running.lineage)? else {
        return Ok(());
    };
    // A backup can predate the comparison of the release with its source.
    // Keep that comparison even after further compiles of the same bundle.
    // A new follow can still be running a version installed before it began.
    let bundle = source.bundle_hash;
    let (original, version) = if follow.installed_number == 0 {
        (running.plan_hash.0, source.compiler_version.clone())
    } else {
        let records = live.core.store().list_upgrade_records(follow.follow_id)?;
        let Some(Statement::Upgrade(release)) = records.last().map(|r| &r.statement) else {
            return Err("Missing installed release".into());
        };
        let released = live
            .core
            .installed_source(PlanHash(release.new_plan))?
            .filter(|stored| stored.bundle_hash == bundle)
            .ok_or("Missing source of a recompiled release")?;
        (release.new_plan, released.compiler_version)
    };
    let key = recompile_key(compiled.plan_hash, bundle);
    let input = (original, bundle, version, compiled);
    retain(
        dir,
        live.core.space_id(),
        key,
        &rmp_serde::to_vec_named(&input)?,
    )
}

/// Installs `prior` again if the host had compiled it from the running plan's
/// source.
fn restore_recompiled(
    dir: &Shared,
    live: &mut Live,
    lineage: LineageId,
    prior: Hash,
) -> HostResult<()> {
    let running = live.core.running(lineage);
    let Some(running) = running.filter(|r| r.plan_hash.0 != prior) else {
        return Ok(());
    };
    let source = live.core.installed_source(running.plan_hash)?;
    let mut source = source.ok_or("Missing source of a recompiled plan")?;
    let key = recompile_key(prior, source.bundle_hash);
    let input = std::fs::read(path(dir, live.core.space_id(), key))?;
    let (original, bundle, version, compiled): (Hash, Hash, String, Box<CompiledPlan>) =
        rmp_serde::from_slice(&input)?;
    if compiled.plan_hash != prior || bundle != source.bundle_hash {
        return Err("Another plan or bundle was kept for a restore".into());
    }
    if original == running.plan_hash.0 && live.core.uncompared_release(&running)? {
        source.compiler_version = version;
    }
    let request = stored_request(&source).map_err(|error| format!("{error:?}"))?;
    live.install_recompiled(running, source, request, compiled)?
        .map_err(|declined| declined.reason)?;
    live.retire_engine()
}

fn pairing(
    live: &Live,
    target: Follow,
    number: u64,
    successor: Hash,
    rest: &mut &[u8],
) -> HostResult<Option<(Vec<u8>, Evidence)>> {
    let Some(input) = rest.strip_prefix(b"CF/replacement/1") else {
        return Ok(None);
    };
    let (id, input) = input
        .split_first_chunk::<32>()
        .ok_or("Missing prior follow")?;
    let (prior, input) = input
        .split_first_chunk::<32>()
        .ok_or("Missing prior plan")?;
    *rest = input;
    let predecessor = live
        .core
        .store()
        .list_follows()?
        .into_iter()
        .find(|f| {
            f.follow_id == *id
                && f.replacement_applied
                && f.origin.owner == target.origin.owner
                && f.settings == target.settings
        })
        .ok_or("Missing replacement decision")?;
    let records = exchange::decode(take(rest)?).ok_or("Missing replacement statements")?;
    let history =
        History::read(&records, Key::from(&predecessor)).ok_or("Invalid replacement history")?;
    let bytes = history.deprecation.ok_or("Missing deprecation")?;
    let Statement::Publication(p) = SignedStatement::decode_stored(&bytes)?.statement else {
        return Err("Invalid deprecation".into());
    };
    let Action::Deprecate {
        replacement: Some(pointer),
        ..
    } = p.action
    else {
        return Err("Missing replacement".into());
    };
    if !history
        .releases
        .iter()
        .any(|r| r.number == p.number && r.plan == *prior)
        || p.publisher.digest() != predecessor.target.publisher.0
        || pointer.lineage != target.target.lineage
        || pointer.source_space.digest() != target.target.source_space
        || !pointer.map.is_some_and(|m| {
            m.publisher.digest() == target.target.publisher.0 && m.number == number
        })
        || !api::release_links(live.core.store())?
            .iter()
            .any(|link| link.plan == *prior)
    {
        return Err("Replacement does not match installation".into());
    }
    // RULING-PENDING(LABEL-97). Rebuild the original pairing from the
    // predecessor publication and the signed target upgrade.
    let source_space = predecessor.target.source_space;
    let link = SuccessionLink {
        issuer: p.publisher.digest(),
        lineage: p.lineage,
        from_plan: *prior,
        to_plan: successor,
    };
    let installed = Some(FollowInstallation {
        space: live.core.space_id(),
        source_space,
        lineage: link.lineage,
        publisher: link.issuer,
    });
    let edge = Evidence::Replacement {
        link,
        source_space,
        installed,
        replacement_lineage: target.target.lineage,
    };
    Ok(Some(([prior.as_slice(), &bytes].concat(), edge)))
}

pub(super) fn restore(dir: &Shared, live: &mut Live, key: Key) -> HostResult<()> {
    let Some(f) = live
        .core
        .store()
        .list_follows()?
        .into_iter()
        .find(|f| f.status == Status::Active && f.installed_number > 0 && Key::from(f) == key)
    else {
        return Ok(());
    };
    let lineage = LineageId(key.lineage);
    let Some(records) = missing_releases(live, &f)? else {
        return Ok(());
    };
    let present = api::release_links(live.core.store())?
        .into_iter()
        .map(|l| l.record)
        .collect::<BTreeSet<_>>();
    let log = live.core.store().follow_history()?;
    let admissions = log
        .admissions()
        .map(|a| (a.record, a))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut prefix = f;
    prefix.installed_number = 0;
    prefix.installed_digest = None;
    for signed in records {
        let digest = signed.digest()?;
        let Statement::Upgrade(u) = &signed.statement else {
            return Err("Invalid upgrade record".into());
        };
        let previous = prefix;
        prefix.installed_number = u.number;
        prefix.installed_digest = Some(u.release_digest);
        if present.contains(&digest) {
            continue;
        }
        let server = dir.following.runtime().key.did();
        verify_statement(&signed, None, server, 0)?;
        let input = std::fs::read(path(dir, f.follow_id, u.release_digest))?;
        let mut rest = input.as_slice();
        let (replacement, edge) = pairing(live, f, u.number, u.new_plan, &mut rest)?.unzip();
        let mut rest = rest
            .strip_prefix(b"CF/release/1")
            .ok_or("Unknown release input")?;
        let statements = exchange::decode(take(&mut rest)?).ok_or("Invalid release input")?;
        let history = History::read(&statements, key).ok_or("Invalid publication")?;
        let release = history
            .releases
            .iter()
            .find(|r| r.digest == u.release_digest)
            .ok_or("Missing release")?;
        let code = take(&mut rest)?;
        let lock = take(&mut rest)?;
        let mut imports = vec![];
        let mut dependencies = Vec::<InstalledPlan>::new();
        for h in &release.imports {
            let bytes = take(&mut rest)?;
            dependencies.push(
                InstalledPlan::install_with_imports(
                    bytes,
                    PlanHash(*h),
                    &dependencies.iter().collect::<Vec<_>>(),
                )
                .map_err(|_| "Invalid import")?,
            );
            imports.push((*h, bytes.to_vec()));
        }
        let next = InstalledPlan::install_with_imports(
            code,
            PlanHash(u.new_plan),
            &dependencies.iter().collect::<Vec<_>>(),
        )
        .map_err(|_| "Invalid executable")?;
        let plan = next.verified();
        let bundle = if rest.is_empty() {
            None
        } else {
            Some(SourceBundle::decode(take(&mut rest)?)?)
        };
        if !rest.is_empty() {
            return Err("Unexpected release material".into());
        }
        let hashes = release
            .imports
            .iter()
            .copied()
            .map(PlanHash)
            .collect::<Vec<_>>();
        let material = follow::Material {
            plan: &plan,
            subplans: &hashes,
            lock,
            bundle: bundle
                .as_ref()
                .map(SourceBundle::hash)
                .transpose()?
                .map(|h| h.0),
        };
        restore_recompiled(dir, live, lineage, u.prior_plan)?;
        let old = prior(&live.core, lineage)?;
        let before = old.as_ref().map(Prior::schema).transpose()?;
        let revision = live.core.running(lineage).map_or(0, |v| v.revision);
        let at = Occasion {
            space: live.core.space_id(),
            staged_revision: revision,
            current_revision: revision,
            now_ms: now(),
        };
        let proof = history
            .publication
            .for_owner(previous, at, before.as_ref(), material, u.number)
            .ok_or("Invalid restored admission")?;
        if commonfabric_core_exec::follow_upgrade_statement!(&proof, server, u.position)
            != signed.statement
        {
            return Err("Release does not match committed decision".into());
        }

        let cutover = api::Cutover {
            evidence: edge.or_else(|| proof.evidence()),
            previous: before.as_ref(),
            migration: migration::restore(dir, live, f, revision, before.as_ref(), &plan, lock)?,
            number: u.number,
            plan: &plan,
            imports: &imports,
            lock,
            bundle: bundle.as_ref(),
            replacement,
            follow: f,
            ingress: proof.ingress(),
            input: input.clone(),
            restored_position: Some(u.position),
            restored_admission: admissions.get(&digest).copied(),
            now_ms: at.now_ms as i64,
        };
        let out = live
            .core
            .cutover_release(cutover, None, |_, _| Ok(digest))?;
        if !matches!(out.disposition, Disposition::Committed { .. }) {
            // The recorded refusal takes a batch, which the image must hold.
            live.retire_engine()?;
            return Err("Restored release refused".into());
        }
        live.position = live
            .core
            .store()
            .reader()?
            .read(|s| Ok(s.image_positions()?.space_position + 1))?;
        live.publication_changed(true)?;
    }
    Ok(())
}
