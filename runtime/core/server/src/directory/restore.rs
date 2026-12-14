//! SERVER-48 recovery information survives replacing the database with an
//! older backup. SQLite remains the authority during ordinary execution.
use super::create::replace;
use crate::HostResult;
use commonfabric_core_exec::outbox::RequestId;
use commonfabric_core_store::{
    binding::{self, Error},
    members::AuthorityRecord,
    outbox::{Attempt, Outbox},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Restore {
    pub ingress: u64,
    pub authority: Vec<AuthorityRecord>,
    pub revocations: Vec<Vec<u8>>,
    attempts: Vec<Attempt>,
}

pub(super) fn read_restore(path: &Path) -> HostResult<Restore> {
    let bytes = fs::read(path)?;
    if bytes.first() == Some(&b'[') {
        return Ok(Restore {
            authority: serde_json::from_slice(&bytes)?,
            ..Default::default()
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn location(database: &Path) -> Option<PathBuf> {
    let space = database.parent()?;
    let data = space.parent()?;
    if database.file_name()? != "space.sqlite" || data.file_name()? != "data" {
        return None;
    }
    Some(data.parent()?.join("restore").join(space.file_name()?))
}

pub(crate) fn record_bound(database: &Path, bound: u64) -> binding::Result<()> {
    let path = location(database).ok_or(Error::Format("Missing restore directory"))?;
    let mut state = read_restore(&path).map_err(|_| Error::Format("Missing restore journal"))?;
    if bound > state.ingress {
        state.ingress = bound;
        let bytes =
            serde_json::to_vec(&state).map_err(|_| Error::Format("Invalid restore journal"))?;
        replace(&path, &bytes).map_err(|_| Error::CommitOutcomeIndeterminate)?;
    }
    Ok(())
}

fn journal(outbox: &Outbox) -> PathBuf {
    let database = outbox.store().path();
    location(database).unwrap_or_else(|| {
        // Standalone dispatcher tests have no directory or space registration.
        let mut name = database.as_os_str().to_owned();
        name.push(".outbox");
        name.into()
    })
}

pub(crate) fn first_dispatch(store: &binding::Store) -> HostResult<bool> {
    if location(store.path()).is_some() {
        return Ok(false);
    }
    let mut cursor = store.path().as_os_str().to_owned();
    cursor.push(".ingress");
    Ok(!PathBuf::from(cursor).try_exists()?)
}

/// Repair either half of an interrupted mirror before sending or settling.
pub(crate) fn reconcile(outbox: &mut Outbox, initial: bool) -> HostResult<()> {
    let path = journal(outbox);
    let ready = outbox.ready()?;
    if !path.try_exists()? {
        // A standalone writer may have queued requests before its first
        // dispatcher. Its ingress journal distinguishes that initial open.
        let mut cursor = outbox.store().path().as_os_str().to_owned();
        cursor.push(".ingress");
        let cursor = PathBuf::from(cursor);
        if location(outbox.store().path()).is_some() || (!ready.is_empty() && !initial) {
            return Err("Missing outbox restore journal".into());
        }
        if !cursor.try_exists()? {
            replace(&cursor, &0u64.to_le_bytes())?;
        }
        replace(&path, &serde_json::to_vec(&Restore::default())?)?;
    }
    let state = read_restore(&path)?;
    let mut ids = ready.into_iter().collect::<std::collections::BTreeSet<_>>();
    // A terminal response may have committed before the last mirror sync.
    for saved in &state.attempts {
        if saved.egress.is_none() && outbox.request(saved.reservation.idempotency_key)?.is_some() {
            ids.insert(saved.reservation.idempotency_key);
        }
    }
    for id in ids {
        for prior in state
            .attempts
            .iter()
            .filter(|r| r.reservation.idempotency_key == id)
        {
            outbox.restore_attempt(prior)?;
        }
        let request = outbox.recover(id)?;
        for number in 1..=request.attempt {
            mirror(outbox, id, number)?;
        }
    }
    Ok(())
}

pub(crate) fn mirror(outbox: &Outbox, id: RequestId, number: u32) -> HostResult<()> {
    let path = journal(outbox);
    let mut state = read_restore(&path)?;
    let current = outbox
        .attempt(id, number)?
        .ok_or("Missing outbox attempt")?;
    if let Some(saved) = state
        .attempts
        .iter_mut()
        .find(|r| r.reservation.idempotency_key == id && r.number == number)
    {
        if *saved == current {
            return Ok(());
        }
        if saved.reservation != current.reservation || saved.egress.is_some() {
            return Err("Conflicting outbox history".into());
        }
        *saved = current;
    } else {
        state.attempts.push(current);
    }
    replace(&path, &serde_json::to_vec(&state)?)
}
