//! A replacement adds a separate lineage. The deprecated lineage, its
//! instances, inputs and rows stay where they are.
use super::*;

pub(super) fn install(
    dir: &Shared,
    live: &mut Live,
    f: Follow,
    source: &Source<'_>,
    history: &History,
    owner: Option<(OwnerApply<'_>, Hash)>,
) -> HostResult<Option<Outcome>> {
    let Some(bytes) = history.deprecation.as_ref() else {
        return Ok(None);
    };
    let signed = SignedStatement::decode_stored(bytes)?;
    let digest = signed.digest()?;
    let Statement::Publication(p) = signed.statement else {
        return Ok(None);
    };
    let Action::Deprecate {
        replacement: Some(pointer),
        ..
    } = p.action
    else {
        return Ok(None);
    };
    let Some(map) = pointer.map else {
        return Ok(None);
    };
    if owner.is_some_and(|(_, d)| d != digest)
        || owner.is_none()
            && (f.settings.mode == api::Mode::Review
                || map.publisher.digest() != f.target.publisher.0)
        || f.replacement_applied
    {
        return Ok(None);
    }
    let lineage = LineageId(f.target.lineage);
    let key = Key {
        source: pointer.source_space.digest(),
        lineage: pointer.lineage,
        issuer: f.origin.owner.0,
    };
    let Some(running) = live.core.running(lineage) else {
        return Ok(None);
    };
    if live.core.running(LineageId(key.lineage)).is_some() {
        return Ok(None);
    }
    let Some(remote) = Source::open_for(dir, key, Some(live.core.space_id())) else {
        return Ok(None);
    };
    let Some(next) = History::read(&remote.records, key) else {
        return Ok(None);
    };
    let Some(release) = next.releases.iter().find(|r| r.number == map.number) else {
        return Ok(None);
    };
    let Some(material) = Material::fetch(&dir.following, &remote, release, f.settings.keeps_source)
    else {
        return Ok(None);
    };
    let old = prior(&live.core, lineage)?.ok_or("Missing predecessor")?;
    let plan = material.plan_after(Some(old.hash))?.verified();
    let before = old.schema()?;
    let released = live.core.compiled_from(lineage);
    let released = released.ok_or("Missing predecessor")?;
    let at = Occasion {
        space: live.core.space_id(),
        staged_revision: running.revision,
        current_revision: running.revision,
        now_ms: now(),
    };
    if source.expires <= at.now_ms || remote.expires <= at.now_ms {
        return Ok(None);
    }
    let mode = match owner {
        None => follow::Apply::Auto,
        Some((e, _)) => {
            follow::Apply::Owner(e.event.session.principal, live.core.store().members())
        }
    };
    let Some(grant) =
        history
            .publication
            .replacement(f, at, mode, (&before, released), &next.publication, &plan)
    else {
        return Ok(None);
    };
    let deployment = &dir.following.runtime().key;

    // The original publisher authorizes the pairing. The target's
    // separate chain authorizes its executable.
    let original = exchange::encode(&source.records);
    let mut payload = b"CF/replacement/1".to_vec();
    payload.extend(f.follow_id);
    payload.extend(released.0);
    payload.extend((original.len() as u64).to_le_bytes());
    payload.extend(original);
    payload.extend(replay::encode(&remote.records, &material)?);
    let cutover = api::Cutover {
        evidence: Some(grant.evidence()),
        previous: None,
        migration: None,
        number: map.number,
        plan: &plan,
        imports: &material.imports,
        lock: &material.lock,
        bundle: material.bundle.as_ref(),
        follow: f,
        ingress: grant.ingress(),
        now_ms: at.now_ms as i64,
        input: payload.clone(),
        restored_position: None,
        restored_admission: None,
        replacement: Some([released.0.as_slice(), bytes].concat()),
    };
    let hashes = release
        .imports
        .iter()
        .copied()
        .map(PlanHash)
        .collect::<Vec<_>>();
    let result = live.core.cutover_release(
        cutover,
        owner.map(|(owner, _)| (owner.current(), owner.peer.session.principal)),
        |tx, revision| {
            let position = tx.positions.space_position;
            let time = at.now_ms as i64;
            let id = grant.record_generation(tx.writer, position, time, plan.hash())?;
            let new = Follow {
                target: grant.target(),
                origin: api::Origin {
                    owner: f.origin.owner,
                    position,
                    recorded_at_ms: time,
                    delegate: None,
                },
                follow_id: id,
                settings: f.settings,
                status: Status::Active,
                installed_digest: None,
                installed_number: 0,
                replacement_applied: false,
            };
            let input = follow::Material {
                plan: &plan,
                subplans: &hashes,
                lock: &material.lock,
                bundle: material.bundle.as_ref().and(release.bundle),
            };
            let guard = || api::Failure::Refused(ReasonClass::Guard);
            let proof = next
                .publication
                .for_owner(new, at, None, input, map.number)
                .ok_or_else(guard)?;
            let signed = commonfabric_core_exec::follow_upgrade_statement!(
                &proof,
                deployment.did(),
                position
            )
            .sign(deployment)
            .map_err(|_| guard())?;
            replay::retain(dir, new.follow_id, proof.digest(), &payload).map_err(|_| guard())?;
            let digest = signed.digest().map_err(|_| guard())?;
            tx.writer.advance_with_admission(
                deployment.did(),
                &signed,
                proof.observation(),
                Some(release_admission(
                    digest,
                    revision,
                    new,
                    owner.map(|(o, _)| o),
                    &[],
                )),
            )?;
            Ok(digest)
        },
    )?;
    Ok(Some(result))
}
