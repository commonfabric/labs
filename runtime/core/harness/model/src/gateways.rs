//! The gateways of a configuration: the implementation of the loop's
//! `Gateways`, and what the binary stores and reads of credentials.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use harness_loop::{Fault, Gateway, Gateways};
use harness_records::{Boundary, Class, CredentialBinding, ModelChoice, WireFormat};
use tokio_rustls::rustls::ClientConfig;

use crate::{
    chat,
    config::{Adapter, Configuration, CredentialSource, Entry, Format, GatewayEntry, ModelEntry},
    credentials::{Bound, CredentialError, CredentialFile, Stored, StoredSignIn, short_digest},
    failure::configuration,
    gateway::{Credential, Environment, Held, ModelGateway, Unproven},
    http::{self, Client},
    recording::Tap,
    responses,
    secret::Secret,
    sign_in::{SignIn, Tokens},
};

/// The owner of a credential that belongs to the deployment and to no
/// person: an API key from a variable of the environment.
const DEPLOYMENT: &str = "deployment";

/// What the credential file holds for one owner at one gateway, without
/// the credential itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialState {
    /// The file holds no credential.
    Absent,
    /// The file holds an API key.
    ApiKey,
    /// The file holds the tokens of a sign-in.
    SignIn {
        /// When the access token expires, in milliseconds since the epoch.
        expires_at_ms: u64,
        /// Whether the service refused to renew the tokens, so that a
        /// person has to sign in again.
        sign_in_again: bool,
    },
}

/// The gateways of a configuration.
pub struct ModelGateways {
    entries: BTreeMap<String, Arc<Entry>>,
    credentials: CredentialFile,
    environment: Arc<dyn Environment>,
    tls: Arc<ClientConfig>,
    pool: http::Pool,
    tap: Option<Arc<dyn Tap>>,
    unproven: Unproven,
}

fn file_fault(file: &CredentialFile, error: &CredentialError) -> Fault {
    configuration(
        "The credential file could not be used.",
        Some(format!("The file {} {error}.", file.path().display())),
    )
}

/// A short name for an account that does not give the account away: the
/// start of a digest of it. A snapshot keeps it, so a session that is
/// restored after a person signed in to another account is refused
/// (AGENT-22, AH-INV-5).
fn account_mark(account: &Secret) -> String {
    short_digest(account.expose())
}

/// Checks the controls a profile states against what the format carries
/// and the model accepts.
fn check_controls(
    format: WireFormat,
    entry: &ModelEntry,
    model: &ModelChoice,
) -> Result<(), String> {
    let known: &[&str] = match format {
        WireFormat::Responses | WireFormat::CodexResponses => &responses::CONTROLS,
        WireFormat::ChatCompletions => &chat::CONTROLS,
    };
    responses::affinity_override(model)?;
    for (name, value) in &model.controls {
        if !known.contains(&name.as_str()) {
            return Err(format!(
                "the format `{}` carries no control named `{name}`",
                format.name()
            ));
        }
        match name.as_str() {
            "max_output_tokens" => {
                if value.as_u64().is_none_or(|bound| bound == 0) {
                    return Err("`max_output_tokens` is not a whole number above zero".into());
                }
            }
            "reasoning_effort" => {
                let Some(effort) = value.as_str() else {
                    return Err("`reasoning_effort` is not a string".into());
                };
                let accepted = &entry.reasoning_efforts;
                if !accepted.is_empty() && !accepted.iter().any(|accepted| accepted == effort) {
                    return Err(format!(
                        "the model does not accept the reasoning effort `{effort}`"
                    ));
                }
            }
            _ => {
                if !value.is_string() {
                    return Err(format!("`{name}` is not a string"));
                }
            }
        }
    }
    for name in &model.native_tools {
        if !entry.native_tools.contains_key(name) {
            return Err(format!("the model has no native tool named `{name}`"));
        }
    }
    Ok(())
}

impl ModelGateways {
    /// The gateways of `configuration`, with credentials from `credentials`
    /// and from `environment`. An entry that cannot be used refuses the
    /// whole configuration, before any request (AGENT-6).
    pub fn new(
        configuration: &Configuration,
        credentials: CredentialFile,
        environment: Arc<dyn Environment>,
    ) -> Result<Self, Fault> {
        let mut entries = BTreeMap::new();
        for (name, entry) in &configuration.gateways {
            let entry = entry.checked(name).map_err(|problem| {
                self::configuration(
                    format!("The gateway `{name}` of the configuration cannot be used."),
                    Some(format!("In the entry `{name}`, {problem}.")),
                )
            })?;
            entries.insert(name.clone(), Arc::new(entry));
        }
        let tls = http::tls()
            .map_err(|problem| self::configuration("TLS could not be set up.", Some(problem)))?;
        Ok(Self {
            entries,
            credentials,
            environment,
            tls,
            pool: http::Pool::default(),
            tap: None,
            unproven: Unproven::default(),
        })
    }

    /// Shows `tap` each exchange of these gateways.
    pub fn with_tap(mut self, tap: Arc<dyn Tap>) -> Self {
        self.tap = Some(tap);
        self
    }

    /// The adapters and the formats each speaks, for the capability
    /// description (RUN-2).
    pub fn adapters() -> Vec<(&'static str, Vec<&'static str>)> {
        Adapter::ALL
            .iter()
            .map(|adapter| {
                let formats = adapter.formats().iter().map(|format| format.name());
                (adapter.name(), formats.collect())
            })
            .collect()
    }

    /// The names of the configuration's gateways.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    fn entry(&self, gateway: &str) -> Result<&Arc<Entry>, Fault> {
        self.entries.get(gateway).ok_or_else(|| {
            configuration(
                format!("The configuration names no gateway `{gateway}`."),
                None,
            )
        })
    }

    /// The entry of a gateway, as the configuration states it.
    pub(crate) fn configured(&self, gateway: &str) -> Option<&GatewayEntry> {
        self.entries.get(gateway).map(|entry| &entry.config)
    }

    /// Every secret held now for requests to a gateway, of every length: what
    /// a request is sent with, and the refresh token, which no request
    /// carries but a recording must not hold either.
    pub(crate) fn secrets(
        &self,
        gateway: &str,
        credential_owner: Option<&str>,
    ) -> Result<Vec<Secret>, Fault> {
        let entry = self.entry(gateway)?;
        let (credential, binding) = self.credential(entry, credential_owner)?;
        Ok(match credential {
            Credential::None => Vec::new(),
            Credential::Key(key) => vec![key],
            Credential::SignIn(_) => match self.stored(entry, &binding.owner)?.0.stored {
                Stored::SignIn(stored) => {
                    vec![stored.access_token, stored.refresh_token, stored.account]
                }
                Stored::ApiKey { key } => vec![key],
            },
        })
    }

    fn client(&self, entry: &Entry) -> Client {
        Client {
            tls: self.tls.clone(),
            pool: self.pool.clone(),
            connect: Duration::from_millis(entry.config.bounds.connect_ms),
            idle: Duration::from_millis(entry.config.bounds.idle_ms),
        }
    }

    /// Whose credential a session that states the owner `stated` uses at a
    /// gateway, and whether it is one the credential file keeps. Nothing is
    /// read, so the credential may be absent. There is no answer where the
    /// configuration holds no such gateway, or nobody is named.
    pub fn credential_owner(&self, gateway: &str, stated: Option<&str>) -> Option<(String, bool)> {
        let entry = self.entries.get(gateway)?;
        match &entry.config.credential {
            CredentialSource::None => Some((stated.unwrap_or(DEPLOYMENT).to_owned(), false)),
            CredentialSource::ApiKey {
                variable: Some(_),
                owner,
            } => Some((owner.as_deref().unwrap_or(DEPLOYMENT).to_owned(), false)),
            CredentialSource::ApiKey { owner, .. } | CredentialSource::SignIn { owner } => {
                Some((stated.or(owner.as_deref())?.to_owned(), true))
            }
        }
    }

    /// The owner whose credential a session uses: the one the session
    /// names, or the one the entry states.
    fn owner<'a>(
        stated: Option<&'a str>,
        entry: &'a Entry,
        configured: Option<&'a String>,
    ) -> Result<&'a str, Fault> {
        stated
            .or(configured.map(String::as_str))
            .filter(|owner| !owner.is_empty())
            .ok_or_else(|| {
                configuration(
                    format!(
                        "Neither the session nor the gateway `{}` names the owner of the \
                         credential.",
                        entry.name
                    ),
                    None,
                )
            })
    }

    /// The credential of `owner` for the entry, and the owner's mark.
    fn stored(&self, entry: &Entry, owner: &str) -> Result<(Bound, String), Fault> {
        let contents = self
            .credentials
            .read()
            .map_err(|error| file_fault(&self.credentials, &error))?;
        let Some(bound) = contents.get(owner, &entry.name) else {
            return Err(configuration(
                format!(
                    "The credential file holds no credential of `{owner}` for the gateway `{}`.",
                    entry.name
                ),
                None,
            ));
        };
        // A credential goes only to the origin it was stored for, whatever
        // address the entry of that name has now (AGENT-22).
        if bound.origin != entry.target.origin() {
            return Err(configuration(
                format!(
                    "The credential of `{owner}` for the gateway `{}` was stored for another \
                     address.",
                    entry.name
                ),
                Some(format!(
                    "It was stored for {} and the entry's address is {}.",
                    bound.origin,
                    entry.target.origin()
                )),
            ));
        }
        Ok((bound.clone(), contents.mark(owner)))
    }

    fn credential(
        &self,
        entry: &Entry,
        stated: Option<&str>,
    ) -> Result<(Credential, CredentialBinding), Fault> {
        let wrong_kind = |owner: &str| {
            configuration(
                format!(
                    "The credential of `{owner}` for the gateway `{}` is not of the kind the \
                     entry states.",
                    entry.name
                ),
                None,
            )
        };
        match &entry.config.credential {
            CredentialSource::None => Ok((
                Credential::None,
                CredentialBinding {
                    owner: stated.unwrap_or(DEPLOYMENT).to_owned(),
                    source: "none".into(),
                    account: None,
                },
            )),
            CredentialSource::ApiKey {
                variable: Some(variable),
                owner,
            } => {
                let owner = owner.as_deref().unwrap_or(DEPLOYMENT);
                // The key of the variable is one owner's. A session that
                // names another owner is not given it (AGENT-22).
                if stated.is_some_and(|stated| stated != owner) {
                    return Err(configuration(
                        format!(
                            "The gateway `{}` has the credential of `{owner}` alone, and the \
                             session names another owner.",
                            entry.name
                        ),
                        None,
                    ));
                }
                let key = self
                    .environment
                    .variable(variable)
                    .filter(|key| !key.trim().is_empty())
                    .ok_or_else(|| {
                        configuration(
                            format!(
                                "The variable `{variable}`, which holds the credential of the \
                                 gateway `{}`, is not set.",
                                entry.name
                            ),
                            None,
                        )
                    })?;
                Ok((
                    Credential::Key(Secret::new(key.trim())),
                    CredentialBinding {
                        owner: owner.to_owned(),
                        source: format!("environment:{variable}"),
                        account: None,
                    },
                ))
            }
            CredentialSource::ApiKey {
                variable: None,
                owner,
            } => {
                let owner = Self::owner(stated, entry, owner.as_ref())?;
                let (bound, mark) = self.stored(entry, owner)?;
                let Stored::ApiKey { key } = bound.stored else {
                    return Err(wrong_kind(owner));
                };
                Ok((
                    Credential::Key(key),
                    CredentialBinding {
                        owner: owner.to_owned(),
                        source: "credential-file".into(),
                        account: Some(mark),
                    },
                ))
            }
            CredentialSource::SignIn { owner } => {
                let owner = Self::owner(stated, entry, owner.as_ref())?;
                let Stored::SignIn(stored) = self.stored(entry, owner)?.0.stored else {
                    return Err(wrong_kind(owner));
                };
                let service = self.sign_in(&entry.name)?;
                if stored.issuer != service.issuer() {
                    return Err(configuration(
                        format!(
                            "The sign-in of `{owner}` for the gateway `{}` was made at another \
                             sign-in service.",
                            entry.name
                        ),
                        None,
                    ));
                }
                if stored.sign_in_again {
                    return Err(Fault {
                        boundary: Boundary::Gateway,
                        class: Class::gateway(),
                        message: format!(
                            "The sign-in of `{owner}` for the gateway `{}` is no longer \
                             accepted. A person has to sign in again.",
                            entry.name
                        ),
                        detail: None,
                    });
                }
                let binding = CredentialBinding {
                    owner: owner.to_owned(),
                    source: "credential-file".into(),
                    account: Some(account_mark(&stored.account)),
                };
                Ok((
                    Credential::SignIn(Box::new(Held {
                        file: self.credentials.clone(),
                        owner: owner.to_owned(),
                        gateway: entry.name.clone(),
                        origin: entry.target.origin(),
                        account: stored.account,
                        service,
                        environment: self.environment.clone(),
                        unproven: self.unproven.clone(),
                    })),
                    binding,
                ))
            }
        }
    }

    /// The sign-in service of a gateway whose credential is a sign-in.
    pub fn sign_in(&self, gateway: &str) -> Result<SignIn, Fault> {
        let entry = self.entry(gateway)?;
        let Some((target, client_id, callback_port)) = &entry.sign_in else {
            return Err(configuration(
                format!("The credential of the gateway `{gateway}` is not a sign-in."),
                None,
            ));
        };
        Ok(SignIn {
            client: self.client(entry),
            target: target.clone(),
            client_id: client_id.clone(),
            callback_port: *callback_port,
        })
    }

    async fn change<T>(
        &self,
        change: impl FnOnce(&mut crate::credentials::Contents) -> T,
    ) -> Result<T, Fault> {
        let fault = |error| file_fault(&self.credentials, &error);
        let mut locked = self.credentials.lock().await.map_err(fault)?;
        let changed = change(&mut locked.contents);
        locked.write().map_err(fault)?;
        Ok(changed)
    }

    /// Stores the tokens of a finished sign-in as the credential of `owner`
    /// for `gateway`. Tokens that name no account, or no refresh token, are
    /// refused: the adapter could neither bind them nor renew them.
    pub async fn store_sign_in(
        &self,
        gateway: &str,
        owner: &str,
        tokens: Tokens,
    ) -> Result<(), Fault> {
        let entry = self.entry(gateway)?;
        let service = self.sign_in(gateway)?;
        let (Some(account), Some(refresh_token)) = (tokens.account, tokens.refresh_token) else {
            return Err(Fault {
                boundary: Boundary::Gateway,
                class: Class::gateway(),
                message: "The sign-in returned tokens that name no account or cannot be renewed, \
                          and they were not kept."
                    .into(),
                detail: None,
            });
        };
        let stored = StoredSignIn {
            issuer: service.issuer(),
            access_token: tokens.access_token,
            refresh_token,
            // Tokens with no stated time are renewed before their first
            // use.
            expires_at_ms: self
                .environment
                .now_ms()
                .saturating_add(tokens.expires_in_ms.unwrap_or(0)),
            account,
            sign_in_again: false,
        };
        let bound = Bound {
            origin: entry.target.origin(),
            stored: Stored::SignIn(stored),
        };
        self.change(|contents| contents.set(owner, gateway, bound))
            .await
    }

    /// Stores an API key as the credential of `owner` for `gateway`.
    pub async fn store_api_key(
        &self,
        gateway: &str,
        owner: &str,
        key: Secret,
    ) -> Result<(), Fault> {
        let entry = self.entry(gateway)?;
        if !matches!(
            entry.config.credential,
            CredentialSource::ApiKey { variable: None, .. }
        ) {
            return Err(configuration(
                format!(
                    "The gateway `{gateway}` does not take an API key from the credential file."
                ),
                None,
            ));
        }
        let bound = Bound {
            origin: entry.target.origin(),
            stored: Stored::ApiKey { key },
        };
        self.change(|contents| contents.set(owner, gateway, bound))
            .await
    }

    /// Removes the credential of `owner` for `gateway`. Returns whether
    /// the file held one.
    pub async fn remove_credential(&self, gateway: &str, owner: &str) -> Result<bool, Fault> {
        self.change(|contents| contents.remove(owner, gateway))
            .await
    }

    /// What the credential file holds for `owner` at `gateway`.
    pub fn credential_state(&self, gateway: &str, owner: &str) -> Result<CredentialState, Fault> {
        let contents = self
            .credentials
            .read()
            .map_err(|error| file_fault(&self.credentials, &error))?;
        Ok(
            match contents.get(owner, gateway).map(|bound| &bound.stored) {
                None => CredentialState::Absent,
                Some(Stored::ApiKey { .. }) => CredentialState::ApiKey,
                Some(Stored::SignIn(stored)) => CredentialState::SignIn {
                    expires_at_ms: stored.expires_at_ms,
                    sign_in_again: stored.sign_in_again,
                },
            },
        )
    }
}

impl Gateways for ModelGateways {
    fn gateway(
        &self,
        model: &ModelChoice,
        credential_owner: Option<&str>,
    ) -> Result<Arc<dyn Gateway>, Fault> {
        // The entry decides the adapter and the format. Nothing is read
        // from the model's name (AGENT-21).
        let entry = self.entry(&model.gateway)?;
        let Some(model_entry) = entry.config.models.get(&model.model) else {
            return Err(configuration(
                format!(
                    "The gateway `{}` of the configuration has no model `{}`.",
                    model.gateway, model.model
                ),
                None,
            ));
        };
        check_controls(entry.config.format, model_entry, model).map_err(|problem| {
            configuration(
                format!(
                    "The profile's model cannot be used at the gateway `{}`.",
                    model.gateway
                ),
                Some(format!("For the model `{}`, {problem}.", model.model)),
            )
        })?;
        let (credential, binding) = self.credential(entry, credential_owner)?;
        Ok(Arc::new(ModelGateway {
            entry: entry.clone(),
            model_name: model.model.clone(),
            model: model_entry.clone(),
            client: self.client(entry),
            credential,
            binding,
            tap: self.tap.clone(),
        }))
    }
}
