//! `config init`: the first configuration and the first profile of a home
//! (RUN-21). Every value of one deployment, such as an address or a model's
//! name, is an argument of the command, and the binary supplies none
//! (AGENT-6).

use std::{num::NonZeroU32, path::Path};

use harness_model::{Adapter, Format};
use harness_records::{
    ContextReplacement, EnforcementMode, Label, Limits, LoopTool, ModelChoice, NetworkPosture,
    Profile, ProfileSet, ProviderEntry, ProviderSource,
};
use serde_json::{Map, Value, json};

use crate::{
    configuration::Configuration,
    home::{self, Home},
    private::{self, Exposure},
    service,
};

/// The name of the gateway and of the profile where the command states none.
const NAME: &str = "main";

/// The owner of a stored credential where the command states none.
const OWNER: &str = "operator";

/// What the command states.
#[derive(Clone, Debug, Default)]
pub(crate) struct Options {
    pub(crate) adapter: String,
    pub(crate) format: Option<String>,
    pub(crate) address: String,
    pub(crate) model: String,
    pub(crate) gateway: Option<String>,
    pub(crate) profile: Option<String>,
    /// The owner of the credential that the home stores.
    pub(crate) owner: Option<String>,
    /// The variable that holds the API key.
    pub(crate) key_variable: Option<String>,
    /// Whether the gateway takes no credential.
    pub(crate) no_key: bool,
    pub(crate) sign_in_address: Option<String>,
    pub(crate) client_id: Option<String>,
    /// The file that holds a profile's entry for the Fabric provider.
    pub(crate) fabric: Option<String>,
}

/// What a person does before the first run.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Credential {
    None,
    Key,
    Variable(String),
    SignIn,
}

/// The two files of a home, checked and not yet written.
#[derive(Debug)]
pub(crate) struct Files {
    configuration: Value,
    profiles: ProfileSet,
    gateway: String,
    profile: String,
    /// The person the Fabric entry acts for.
    person: Option<String>,
    credential: Credential,
}

/// The label of what `person` may read.
fn readable(person: &str) -> Label {
    Label(commonfabric_core_kernel::Label {
        confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(person.into())]],
        ..Default::default()
    })
}

/// The people that the Fabric entries of `profile` act for.
fn people(profile: &Profile) -> Result<Vec<String>, String> {
    let settings = profile
        .providers
        .iter()
        .filter_map(|entry| match &entry.source {
            ProviderSource::BuiltIn { provider, settings } if provider == "fabric" => {
                Some(settings)
            }
            _ => None,
        });
    settings.map(person_of).collect()
}

/// The person that the Fabric provider with `settings` acts for.
fn person_of(settings: &Map<String, Value>) -> Result<String, String> {
    serde_json::from_value::<harness_fabric::Settings>(Value::Object(settings.clone()))
        .map_err(|_| "Invalid Fabric provider settings.".to_owned())?
        .person()
        .map(|person| person.to_string())
        .map_err(|error| error.to_string())
}

/// `config person`: names the person that the profile `stated` works for in
/// its `ceiling` and in its gateway's `service` label. Returns what changed.
pub(crate) fn name_person(home: &Home, stated: Option<String>) -> Result<String, String> {
    let name = harness_records::ProfileName::from(stated.unwrap_or_else(|| NAME.into()));
    let mut configuration = home.configuration()?;
    let mut profiles = home.profiles()?;
    let profile = profiles
        .get_mut(&name)
        .ok_or_else(|| format!("There is no profile `{name}`."))?;
    let mut named = people(profile)?;
    for queue in &configuration.requests {
        if let Some(person) = queue.person(&name) {
            named.push(person.map_err(|error| error.to_string())?);
        }
    }
    named.sort();
    named.dedup();
    let [person] = &named[..] else {
        return Err(format!(
            "The profile `{name}` works for {} people, and the command names one. Edit the \
             profile's `ceiling` and the gateway's `service` label.",
            named.len()
        ));
    };
    let gateway = profile.model.gateway.to_string();
    let entry = configuration
        .gateways
        .get_mut(gateway.as_str())
        .ok_or_else(|| format!("There is no gateway `{gateway}`."))?;
    let readable = readable(person);
    // Each clause of these labels names somebody whose data is admitted, so a
    // further clause takes nothing away.
    let admit = |label: &mut Label| {
        let missing = !commonfabric_core_kernel::can_write(&readable.0, &label.0);
        if missing {
            label
                .0
                .confidentiality
                .extend(readable.0.confidentiality.clone());
        }
        missing
    };
    // The gateway comes first: a ceiling above its label cannot be used.
    let service = admit(&mut entry.service);
    let ceiling = admit(&mut profile.ceiling);
    let mut before = None;
    if service {
        let label = json!(entry.service);
        before = Some(change(
            &home.configuration_file(),
            Exposure::Read,
            |file| file["gateways"][&gateway]["service"] = label,
        )?);
    }
    if ceiling {
        let label = json!(profile.ceiling);
        let changed = change(&home.profiles_file(), Exposure::None, |file| {
            file["profiles"][name.as_str()]["ceiling"] = label;
        });
        if let Err(problem) = changed {
            // The gateway admits the person only together with the profile.
            let undone = before.map(|bytes| private::write(&home.configuration_file(), &bytes));
            return Err(match undone {
                Some(Err(other)) => format!("{problem} {other}"),
                _ => problem,
            });
        }
    }
    Ok(if service || ceiling {
        format!(
            "The profile `{name}` now admits what {person} can read, and may send it to the model \
             provider of the gateway `{gateway}`. Restart `cf-harness serve` if it runs."
        )
    } else {
        format!("The profile `{name}` and the gateway `{gateway}` already name {person}.")
    })
}

/// Changes the JSON file at `path` and leaves its other values. Returns what
/// the file held before.
fn change(
    path: &Path,
    exposure: Exposure,
    edit: impl FnOnce(&mut Value),
) -> Result<Vec<u8>, String> {
    let bytes = private::read(path, exposure)?
        .ok_or_else(|| format!("There is no file {}.", path.display()))?;
    let mut file: Value = home::parse(path, &bytes)?;
    edit(&mut file);
    private::write(path, format!("{file:#}\n").as_bytes())?;
    Ok(bytes)
}

/// A name that a later command is given: it needs no quotes in a shell and
/// is never read as an option.
fn name(stated: Option<String>, what: &str) -> Result<String, String> {
    let name = stated.unwrap_or_else(|| NAME.into());
    let held = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    if name.is_empty() || name.starts_with('-') || !name.bytes().all(held) {
        return Err(format!(
            "The name of the {what} holds letters, digits, `.`, `_`, and `-`, and does not start \
             with `-`."
        ));
    }
    Ok(name)
}

/// Whether `text` can name a variable. A key given in place of the name
/// would otherwise be written into the configuration.
fn names_variable(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|first: char| first.is_ascii_digit())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// The Fabric provider's entry in the file at `path`. An entry of another
/// kind is refused: a tool endpoint's holds a secret.
fn fabric(path: &str) -> Result<ProviderEntry, String> {
    let path = Path::new(path);
    let bytes = private::read(path, Exposure::Read)?
        .ok_or_else(|| format!("There is no file {}.", path.display()))?;
    let entry: ProviderEntry = home::parse(path, &bytes)?;
    match &entry.source {
        ProviderSource::BuiltIn { provider, settings } if provider == "fabric" => {
            harness_fabric::Fabric::new(settings)
                .map_err(|fault| format!("{}: {}", path.display(), fault.message))?;
        }
        _ => {
            return Err(format!(
                "The file {} holds no entry of the built-in provider `fabric`.",
                path.display()
            ));
        }
    }
    Ok(entry)
}

impl Files {
    /// The files `options` describe. Nothing is written, and a refusal says
    /// which argument cannot be used.
    pub(crate) fn new(home: &Home, options: Options) -> Result<Self, String> {
        let gateway = name(options.gateway, "gateway")?;
        let profile = name(options.profile, "profile")?;
        if options.model.is_empty() {
            return Err("`--model` names no model.".into());
        }
        let adapter = Adapter::ALL
            .into_iter()
            .find(|adapter| adapter.name() == options.adapter)
            .ok_or_else(|| {
                let names = Adapter::ALL.map(|adapter| format!("`{}`", adapter.name()));
                format!("`--adapter` is one of {}.", names.join(" and "))
            })?;
        let formats = adapter.formats();
        let format = match (&options.format, formats) {
            (None, [only]) => *only,
            (stated, _) => *formats
                .iter()
                .find(|format| Some(format.name()) == stated.as_deref())
                .ok_or_else(|| {
                    let names: Vec<_> = formats
                        .iter()
                        .map(|format| format!("`{}`", format.name()))
                        .collect();
                    format!(
                        "The adapter `{}` needs `--format`, which is one of {}.",
                        adapter.name(),
                        names.join(" and ")
                    )
                })?,
        };

        let provider = options.fabric.as_deref().map(fabric).transpose()?;
        let mut starter = starter(&gateway, options.model.clone(), provider);
        // The agent may read what its person may, so both labels name them.
        let person = people(&starter)?.pop();
        if let Some(person) = &person {
            starter.ceiling = readable(person);
        }

        let owned = options.owner.is_some();
        let owner = options.owner.unwrap_or_else(|| OWNER.into());
        let mut entry = json!({
            "adapter": adapter,
            "format": format,
            "address": options.address,
            "service": &starter.ceiling,
            "models": { &options.model: {} },
        });
        let credential = match adapter {
            Adapter::Codex => {
                let (Some(address), Some(client_id), None, false) = (
                    options.sign_in_address,
                    options.client_id,
                    &options.key_variable,
                    options.no_key,
                ) else {
                    return Err(
                        "The adapter `codex` takes the credential of a sign-in. It needs \
                         `--sign-in-address` and `--client-id`, and takes neither \
                         `--key-variable` nor `--no-key`."
                            .into(),
                    );
                };
                entry["credential"] = json!({ "kind": "sign-in", "owner": owner });
                entry["sign_in"] = json!({ "address": address, "client_id": client_id });
                Credential::SignIn
            }
            Adapter::OpenaiCompatible => {
                if options.sign_in_address.is_some() || options.client_id.is_some() {
                    return Err(
                        "`--sign-in-address` and `--client-id` are options of the adapter `codex`."
                            .into(),
                    );
                }
                let (stated, credential) = match (options.key_variable, options.no_key, owned) {
                    (None, false, _) => (
                        json!({ "kind": "api-key", "owner": owner }),
                        Credential::Key,
                    ),
                    (Some(variable), false, false) => {
                        if !names_variable(&variable) {
                            return Err("`--key-variable` takes the name of a variable, which \
                                        holds letters, digits, and `_`. It does not take the key."
                                .into());
                        }
                        (
                            json!({ "kind": "api-key", "variable": variable }),
                            Credential::Variable(variable),
                        )
                    }
                    (None, true, false) => (json!({ "kind": "none" }), Credential::None),
                    _ => {
                        return Err(
                            "The command takes one of `--owner`, `--key-variable`, and `--no-key`."
                                .into(),
                        );
                    }
                };
                entry["credential"] = stated;
                credential
            }
        };

        let configuration = json!({ "gateways": { &gateway: entry } });
        let read: Configuration = home::parse(
            &home.configuration_file(),
            configuration.to_string().as_bytes(),
        )?;
        service::gateways(home, &read)?;

        let profiles = ProfileSet {
            profiles: [(profile.as_str().into(), starter)].into(),
        };
        Ok(Self {
            configuration,
            profiles,
            gateway,
            profile,
            person,
            credential,
        })
    }

    /// Writes both files, or neither where the home holds one of them or a
    /// write fails.
    pub(crate) fn write(&self, home: &Home) -> Result<(), String> {
        let paths = [home.profiles_file(), home.configuration_file()];
        for path in &paths {
            // A link that leads nowhere is there too.
            match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "The file {} cannot be read: {error}.",
                        path.display()
                    ));
                }
                Ok(_) => {
                    return Err(format!(
                        "The file {} exists, and `config init` changes no file. Nothing was \
                         written. Edit the file, or name another home with `--home`.",
                        path.display()
                    ));
                }
            }
        }
        let text = |value: Value| format!("{value:#}\n").into_bytes();
        let profiles = serde_json::to_value(&self.profiles).map_err(|error| error.to_string())?;
        let [profiles_file, configuration_file] = &paths;
        let written = private::create(profiles_file, &text(profiles))?;
        match private::create(configuration_file, &text(self.configuration.clone())) {
            Ok(_) => Ok(()),
            Err(problem) => Err(written.undo(problem)),
        }
    }

    /// The commands that lead from the files to a first run. `home` is the
    /// directory they have to name, where the command line named it.
    pub(crate) fn next(&self, home: Option<&Path>) -> String {
        let home = home
            .map(|path| {
                let path = path.display().to_string().replace('\'', r"'\''");
                format!(" --home '{path}'")
            })
            .unwrap_or_default();
        let gateway = &self.gateway;
        let credential = match &self.credential {
            Credential::None => String::new(),
            Credential::Key => format!(
                "Store the gateway's API key, which the command reads from standard input:\n  \
                 cf-harness auth key {gateway}{home} < KEY-FILE\n"
            ),
            Credential::Variable(variable) => {
                format!("Set the variable {variable} to the gateway's API key.\n")
            }
            Credential::SignIn => {
                format!("Sign in to the gateway:\n  cf-harness auth login {gateway}{home}\n")
            }
        };
        let person = self.person.as_ref().map_or_else(String::new, |person| {
            format!(
                "The profile admits what {person} can read, and may send it to the model provider \
                 of the gateway `{gateway}`.\n"
            )
        });
        format!(
            "{person}{credential}Run a prompt:\n  cf-harness run --profile {}{home} \"Say hello.\"",
            self.profile
        )
    }
}

/// A profile whose session is shown public material alone until its ceiling
/// names a person. It reaches no file and no network, and has the tools of
/// `provider` and no other provider's.
fn starter(gateway: &str, model: String, provider: Option<ProviderEntry>) -> Profile {
    Profile {
        instructions: None,
        model: ModelChoice {
            gateway: gateway.into(),
            model,
            controls: Map::new(),
            native_tools: Vec::new(),
        },
        limits: Limits {
            model_requests: 20,
            tool_calls: 40,
            elapsed_ms: 600_000,
            output_bytes: 1024 * 1024,
            model_attempts: NonZeroU32::MIN.saturating_add(2),
            context_tokens: None,
            cost: None,
        },
        ceiling: Label::default(),
        prompt_confidentiality: None,
        enforcement: EnforcementMode::EnforceStrict,
        context_replacement: ContextReplacement::Never {},
        providers: provider.into_iter().collect(),
        loop_tools: vec![LoopTool::Finish],
        child_profiles: Vec::new(),
        mounts: Vec::new(),
        working_directory: "/".into(),
        network: NetworkPosture::None {},
        skills: Vec::new(),
        owes: Vec::new(),
        owed_reminders: None,
        attachments: None,
        idle_ms: None,
        pending_ms: None,
        child_runs_at_once: None,
    }
}
