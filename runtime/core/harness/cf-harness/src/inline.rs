//! The profiles that callers sent with `session.open` (RUN-13).
//!
//! A snapshot holds the digest of each secret of its profile and never the
//! secret, so a session opened from a profile its caller sent could not be
//! restored from the store alone. The harness keeps the profile, with the
//! child profiles that came with it, as a file of its home that only its
//! owner may read, until the session is closed. No record and no export
//! holds it, and a restore compares it with the snapshot (RUN-5).

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use harness_records::{Profile, ProfileName, SessionId};
use serde::{Deserialize, Serialize};

use crate::{
    home,
    private::{self, Exposure},
};

/// What a caller sent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Sent {
    /// The session's profile, unless the caller named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) profile: Option<Profile>,
    /// The child profiles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) child_profiles: BTreeMap<ProfileName, Profile>,
}

/// The directory of the profiles that callers sent.
#[derive(Clone, Debug)]
pub(crate) struct SentProfiles(PathBuf);

impl SentProfiles {
    pub(crate) fn open(directory: PathBuf) -> Result<Self, String> {
        private::directory(&directory)?;
        Ok(Self(directory))
    }

    /// The file of a session. A session's identifier is one the harness
    /// made or the store has accepted, so it names no other directory.
    fn file(&self, session: &SessionId) -> Result<PathBuf, String> {
        if harness_store::is_session_id(session.as_str()) {
            Ok(self.0.join(format!("{session}.json")))
        } else {
            Err("The session's identifier is not one.".into())
        }
    }

    pub(crate) fn keep(&self, session: &SessionId, sent: &Sent) -> Result<(), String> {
        let bytes = serde_json::to_vec(sent).map_err(|error| error.to_string())?;
        private::write(&self.file(session)?, &bytes)
    }

    /// What was sent for `session`, or nothing.
    pub(crate) fn read(&self, session: &SessionId) -> Result<Sent, String> {
        let path = self.file(session)?;
        match private::read(&path, Exposure::None)? {
            Some(bytes) => home::parse(&path, &bytes),
            None => Ok(Sent::default()),
        }
    }

    pub(crate) fn remove(&self, session: &SessionId) {
        if let Ok(path) = self.file(session) {
            remove(&path);
        }
    }
}

/// Removes a file that may not be there.
fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "cf-harness: the file {} cannot be removed: {error}",
            path.display()
        );
    }
}
