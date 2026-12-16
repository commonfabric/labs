//! The commands that read and change the model credentials of the harness's
//! home (RUN-21). The model gateway's crate holds the sign-in and the file.

use std::{
    io::{IsTerminal, Read},
    time::Duration,
};

use harness_model::{CredentialSource, CredentialState, DevicePoll, ModelGateways, Secret};

use crate::{configuration::Configuration, home::Home, service};

/// How long a person has to finish a sign-in in a browser.
const BROWSER_WAIT: Duration = Duration::from_secs(10 * 60);

/// What an `auth` command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Auth {
    /// Signs in, in a browser of this machine or with a device code.
    Login { device: bool },
    /// Stores the API key on standard input.
    Key,
    /// Removes the credential.
    Logout,
}

/// The owner whose credential a command acts on: the one the command
/// states, or the one the gateway's entry does.
fn owner(
    configuration: &Configuration,
    gateway: &str,
    stated: Option<String>,
) -> Result<String, String> {
    let entry = configuration
        .gateways
        .get(gateway)
        .ok_or_else(|| format!("The configuration names no gateway `{gateway}`."))?;
    let configured = match &entry.credential {
        CredentialSource::None => None,
        CredentialSource::ApiKey { owner, .. } | CredentialSource::SignIn { owner } => {
            owner.clone()
        }
    };
    // An owner with no name is one no session can state.
    stated
        .or(configured)
        .filter(|owner| !owner.is_empty())
        .ok_or_else(|| {
            format!("Neither `--owner` nor the gateway `{gateway}` names the credential's owner.")
        })
}

fn said(fault: harness_loop::Fault) -> String {
    match fault.detail {
        Some(detail) => format!("{} {detail}", fault.message),
        None => fault.message,
    }
}

/// Runs an `auth` command.
pub(crate) async fn auth(
    home: &Home,
    configuration: &Configuration,
    auth: Auth,
    gateway: &str,
    stated: Option<String>,
) -> Result<(), String> {
    let gateways = service::gateways(home, configuration)?;
    let owner = owner(configuration, gateway, stated)?;
    match auth {
        Auth::Key => {
            let mut key = String::new();
            if std::io::stdin().is_terminal() {
                return Err("The key is read from standard input, not from a terminal.".into());
            }
            std::io::stdin()
                .read_to_string(&mut key)
                .map_err(|error| format!("The key cannot be read: {error}."))?;
            let key = key.trim();
            if key.is_empty() {
                return Err("Standard input holds no key.".into());
            }
            gateways
                .store_api_key(gateway, &owner, Secret::new(key))
                .await
                .map_err(said)?;
            println!("The key of `{owner}` for the gateway `{gateway}` is stored.");
        }
        Auth::Logout => {
            let held = gateways
                .remove_credential(gateway, &owner)
                .await
                .map_err(said)?;
            println!(
                "{}",
                if held {
                    "The credential is removed."
                } else {
                    "The home held no such credential."
                }
            );
        }
        Auth::Login { device } => {
            let service = gateways.sign_in(gateway).map_err(said)?;
            let tokens = if device {
                with_code(&service).await?
            } else {
                let authorization = service
                    .authorization()
                    .await
                    .map_err(|error| error.to_string())?;
                println!("Open this page to sign in:\n{}", authorization.url);
                let code = tokio::time::timeout(BROWSER_WAIT, authorization.receive())
                    .await
                    .map_err(|_| "Nobody signed in in time.".to_owned())?
                    .map_err(|error| error.to_string())?;
                service
                    .exchange(&authorization, &code)
                    .await
                    .map_err(|error| error.to_string())?
            };
            gateways
                .store_sign_in(gateway, &owner, tokens)
                .await
                .map_err(said)?;
            println!("`{owner}` is signed in to the gateway `{gateway}`.");
        }
    }
    Ok(())
}

async fn with_code(service: &harness_model::SignIn) -> Result<harness_model::Tokens, String> {
    let device = service
        .device_code()
        .await
        .map_err(|error| error.to_string())?;
    println!(
        "Open {} and enter the code {}",
        device.verification_url, device.user_code
    );
    let mut interval = Duration::from_millis(device.interval_ms);
    let ends = tokio::time::Instant::now() + Duration::from_millis(device.lifetime_ms);
    while tokio::time::Instant::now() < ends {
        tokio::time::sleep(interval).await;
        match service
            .device_poll(&device)
            .await
            .map_err(|error| error.to_string())?
        {
            DevicePoll::Signed(tokens) => return Ok(tokens),
            DevicePoll::Pending { slow_down: true } => interval += Duration::from_secs(5),
            DevicePoll::Pending { slow_down: false } => {}
        }
    }
    Err("The code expired before anyone used it.".into())
}

/// One line for each gateway: the credential it takes, whose it is, and
/// whether the home holds it. No line holds a credential.
pub(crate) fn credentials(
    gateways: &ModelGateways,
    configuration: &Configuration,
) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for (name, entry) in &configuration.gateways {
        let held = |owner: &Option<String>| -> Result<String, String> {
            let Some(owner) = owner else {
                return Ok("the owner is stated with each session".into());
            };
            let state = gateways.credential_state(name, owner).map_err(said)?;
            Ok(match state {
                CredentialState::Absent => format!("`{owner}` has none in the home"),
                CredentialState::ApiKey => format!("the API key of `{owner}`"),
                CredentialState::SignIn {
                    sign_in_again: false,
                    ..
                } => format!("the sign-in of `{owner}`"),
                CredentialState::SignIn {
                    sign_in_again: true,
                    ..
                } => format!("the sign-in of `{owner}`, who has to sign in again"),
            })
        };
        let credential = match &entry.credential {
            CredentialSource::None => "none is needed".into(),
            CredentialSource::ApiKey {
                variable: Some(variable),
                ..
            } => format!("the API key in the variable `{variable}`"),
            CredentialSource::ApiKey {
                variable: None,
                owner,
            }
            | CredentialSource::SignIn { owner } => held(owner)?,
        };
        lines.push(format!("{name}: {credential}"));
    }
    Ok(lines)
}
