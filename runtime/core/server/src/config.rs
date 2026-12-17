//! SERVER-63 idle work policy.

use crate::HostResult;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundCatchup {
    #[default]
    MeasureOnly,
    Budgeted,
}

impl BackgroundCatchup {
    pub fn from_env() -> HostResult<Self> {
        match std::env::var("CF_BACKGROUND_CATCHUP") {
            Ok(value) => value.parse(),
            Err(std::env::VarError::NotPresent) => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }
}

impl std::str::FromStr for BackgroundCatchup {
    type Err = Box<dyn std::error::Error + Send + Sync>;
    fn from_str(value: &str) -> HostResult<Self> {
        match value {
            "measure-only" => Ok(Self::MeasureOnly),
            "budgeted" => Ok(Self::Budgeted),
            _ => Err("CF_BACKGROUND_CATCHUP must be measure-only or budgeted".into()),
        }
    }
}
