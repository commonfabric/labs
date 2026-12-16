//! The harness's home: the directory that holds its configuration, its
//! profiles, its model credentials, and, unless the configuration names
//! another place, its store (RUN-21).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use harness_records::{Profile, ProfileName, ProfileSet};
use serde::de::DeserializeOwned;

use crate::{
    configuration::Configuration,
    private::{self, Exposure},
};

/// The variable that names the harness's home.
pub const HOME_VARIABLE: &str = "CF_HARNESS_HOME";

/// The harness's home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home {
    path: PathBuf,
}

impl Home {
    /// The home at `stated`, or at what the environment names, or in the
    /// user's own directory. The directory is created private where it does
    /// not exist, and one that another user could read or change is refused.
    pub fn open(stated: Option<PathBuf>) -> Result<Self, String> {
        let path = stated
            .or_else(|| std::env::var_os(HOME_VARIABLE).map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cf-harness")))
            .ok_or("Neither `--home`, nor `CF_HARNESS_HOME`, nor `HOME` names a directory.")?;
        let path = std::path::absolute(&path)
            .map_err(|error| format!("{} is not a path: {error}.", path.display()))?;
        private::directory(&path)?;
        Ok(Self { path })
    }

    /// The home's directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file that holds the configuration.
    pub fn configuration_file(&self) -> PathBuf {
        self.path.join("configuration.json")
    }

    /// The file that holds the named profiles (RUN-13).
    pub fn profiles_file(&self) -> PathBuf {
        self.path.join("profiles.json")
    }

    /// The file that holds the model credentials.
    pub fn credentials_file(&self) -> PathBuf {
        self.path.join("model-credentials.json")
    }

    /// The directory that holds the profiles that callers sent.
    pub fn sent_profiles(&self) -> PathBuf {
        self.path.join("sent-profiles")
    }

    /// The socket `serve` listens on where its command names none.
    pub fn socket(&self) -> PathBuf {
        self.path.join("serve.sock")
    }

    /// The work root (AGENT-52).
    pub fn work_root(&self, configuration: &Configuration) -> PathBuf {
        match &configuration.work_root {
            Some(root) => self.path.join(root),
            None => self.path.join("store"),
        }
    }

    /// The configuration. A home with none has an empty one.
    pub fn configuration(&self) -> Result<Configuration, String> {
        // The file says whose commands have authority, and holds no secret.
        let configuration: Configuration = read(&self.configuration_file(), Exposure::Read)?;
        configuration.check()?;
        Ok(configuration)
    }

    /// The named profiles. A home with no file of them has none.
    pub fn profiles(&self) -> Result<BTreeMap<ProfileName, Profile>, String> {
        // A profile holds the secret of each of its tool endpoints.
        let set: Option<ProfileSet> = read(&self.profiles_file(), Exposure::None)?;
        Ok(set.map(|set| set.profiles).unwrap_or_default())
    }
}

fn read<T: DeserializeOwned + Default>(path: &Path, exposure: Exposure) -> Result<T, String> {
    match private::read(path, exposure)? {
        None => Ok(T::default()),
        Some(bytes) => parse(path, &bytes),
    }
}

/// Reads `bytes`, the content of the file at `path`. The failure names the
/// member at fault or the place in the file, and no value of the file: a
/// profile holds secrets, and one written where another type belongs is a
/// value too.
pub fn parse<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|error| {
        let said = error.to_string();
        let shown = match said.split_once(", expected ") {
            Some((found, expected)) if found.starts_with("invalid ") => {
                format!("a value is not what belongs there, which is {expected}")
            }
            _ => said,
        };
        format!("The file {} cannot be used: {shown}.", path.display())
    })
}

#[cfg(test)]
mod tests {
    use harness_kit::temp::TempDir;

    use super::*;

    #[test]
    fn a_home_with_no_files_has_an_empty_configuration_and_no_profile() {
        let root = TempDir::new("home").unwrap();
        let home = Home::open(Some(root.path().join("home"))).unwrap();
        assert_eq!(home.configuration().unwrap(), Configuration::default());
        assert!(home.profiles().unwrap().is_empty());
    }

    #[test]
    fn a_profile_with_a_field_outside_its_schema_is_refused_with_the_files_name() {
        let root = TempDir::new("home").unwrap();
        let home = Home::open(Some(root.path().to_owned())).unwrap();
        private::write(
            &home.profiles_file(),
            br#"{"profiles":{"main":{"celing":{}}}}"#,
        )
        .unwrap();
        let refused = home.profiles().unwrap_err();
        assert!(refused.contains("celing"), "{refused}");
        assert!(refused.contains("profiles.json"), "{refused}");
    }

    #[test]
    fn a_failure_to_read_the_profiles_shows_no_value_of_theirs() {
        let root = TempDir::new("home").unwrap();
        let home = Home::open(Some(root.path().to_owned())).unwrap();
        let mut profile =
            serde_json::to_value(harness_kit::scenario::kit_base_profile().unwrap()).unwrap();
        profile["providers"] = serde_json::json!([{ "name": "bakery", "source": {
            "tool_endpoint": { "connect": { "loopback": "127.0.0.1:1" },
                               "secret": "a-secret-in-the-wrong-place" } } }]);
        let set = serde_json::json!({ "profiles": { "main": profile } });
        private::write(&home.profiles_file(), set.to_string().as_bytes()).unwrap();
        let refused = home.profiles().unwrap_err();
        assert!(!refused.contains("a-secret-in"), "{refused}");
        assert!(refused.contains("line 1"), "{refused}");
    }

    #[test]
    fn the_work_root_is_in_the_home_unless_the_configuration_names_another() {
        let root = TempDir::new("home").unwrap();
        let home = Home::open(Some(root.path().to_owned())).unwrap();
        let mut configuration = Configuration::default();
        assert_eq!(home.work_root(&configuration), root.path().join("store"));
        configuration.work_root = Some("/elsewhere".into());
        assert_eq!(home.work_root(&configuration), Path::new("/elsewhere"));
    }
}
