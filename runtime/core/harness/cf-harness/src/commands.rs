//! The commands of the binary (RUN-1).

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use harness_records::{DescribeParams, ProfileChoice, SessionId};

use crate::{
    connection::{self, Access, Admission},
    describe, export,
    home::Home,
    init, run,
    service::{Grant, Injected, Service},
    sign_in::{self, Auth},
    socket::Socket,
};

const USAGE: &str = "\
usage: cf-harness COMMAND [--home DIRECTORY] [OPTION...]

  describe [--profile NAME | --profile-file PATH]
      Prints the capability description. With a profile, it also says what a
      session of the profile would be offered. It sends no model request.
  run (--profile NAME | --profile-file PATH) [--run-manifest PATH] [--keep-open] [--json] PROMPT
      Opens a session, runs one turn, prints the result, and closes the
      session. A PROMPT of `-` is read from standard input.
  run --session SESSION [--run-manifest PATH] [--json] [PROMPT]
      Resumes the session's run, or starts its next turn.
  serve [--requests] [--socket PATH] [--console] | serve --stdio [--requests]
      Serves the control protocol on a Unix socket, `serve.sock` of the home
      where none is named, or on standard input and output. With
      --console, prints the loopback URL of the console on standard error.
      With --requests, follows the configured delegated request queues.
  export --session SESSION --to DIRECTORY
      Writes a session's records as files.
  audit DIRECTORY [--signer DID]
      Verifies an export offline and prints the session signer.
  auth login GATEWAY [--owner OWNER] [--device]
  auth key GATEWAY [--owner OWNER]
  auth logout GATEWAY [--owner OWNER]
      Signs in to a gateway, stores the API key on standard input, or removes
      the credential.
  config init --adapter openai-compatible --format responses|chat-completions
      --address URL --model MODEL [--owner OWNER | --key-variable NAME | --no-key]
  config init --adapter codex --address URL --model MODEL
      --sign-in-address URL --client-id ID [--owner OWNER]
      Writes a first configuration and a profile into a home that has neither,
      and prints the commands that lead to a first run. It changes no file
      that exists. Both forms take --gateway NAME and --profile NAME, which
      are `main` where not stated, and --fabric FILE, which adds the file's
      entry of the Fabric provider to the profile.
  config person [--profile NAME]
      Lets the profile `main`, or NAME, work with what the person of its Fabric
      delegation can read, and its gateway's model provider receive it.
  config check | config path
      Checks the home's files, or prints the home's path.
  models
      Lists the models of the configuration's gateways.
  whoami
      Says whose credentials and whose commands this home uses.

The home is `--home`, or CF_HARNESS_HOME, or `.cf-harness` of the user's own
directory.";

/// The status of a command whose arguments cannot be used (RUN-23).
const ARGUMENTS: u8 = 2;

/// Why a command ended.
enum End {
    /// The arguments cannot be used.
    Arguments(String),
    /// The command failed.
    Failed(String),
}

impl From<String> for End {
    fn from(problem: String) -> Self {
        Self::Failed(problem)
    }
}

/// The arguments after the command's name.
#[derive(Default)]
struct Arguments {
    home: Option<PathBuf>,
    values: Vec<(&'static str, String)>,
    flags: Vec<&'static str>,
    rest: Vec<String>,
}

impl Arguments {
    /// Reads `given`, in which each option of `values` is followed by a
    /// value and each of `flags` stands alone. An argument after `--` is
    /// never an option.
    fn read(
        given: Vec<String>,
        values: &[&'static str],
        flags: &[&'static str],
    ) -> Result<Self, End> {
        let mut read = Self::default();
        let mut given = given.into_iter();
        while let Some(argument) = given.next() {
            if argument == "--" {
                read.rest.extend(given);
                break;
            }
            if !argument.starts_with("--") {
                read.rest.push(argument);
                continue;
            }
            let (name, stated) = match argument.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (argument.as_str(), None),
            };
            if let Some(flag) = flags.iter().find(|flag| **flag == name && stated.is_none()) {
                read.flags.push(flag);
                continue;
            }
            let known = ["--home"]
                .iter()
                .chain(values)
                .find(|value| **value == name)
                .ok_or_else(|| End::Arguments(format!("`{name}` is no option of this command.")))?;
            let value = stated
                .or_else(|| given.next())
                .ok_or_else(|| End::Arguments(format!("`{name}` takes a value.")))?;
            if *known == "--home" {
                read.home = Some(value.into());
            } else {
                read.values.push((known, value));
            }
        }
        Ok(read)
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    /// The value of an option that may be stated once.
    fn value(&mut self, name: &str) -> Result<Option<String>, End> {
        let mut stated = self
            .values
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| *n == name);
        let first = stated.next().map(|(index, _)| index);
        if stated.next().is_some() {
            return Err(End::Arguments(format!("`{name}` is stated twice.")));
        }
        Ok(first.map(|index| self.values.remove(index).1))
    }

    fn required(&mut self, name: &str) -> Result<String, End> {
        self.value(name)?
            .ok_or_else(|| End::Arguments(format!("The command needs `{name}`.")))
    }

    /// The one argument that is no option, where there is one.
    fn single(&mut self, what: &str) -> Result<Option<String>, End> {
        if self.rest.len() > 1 {
            return Err(End::Arguments(format!(
                "The command takes one {what}. One of several words is written in quotes."
            )));
        }
        Ok(self.rest.pop())
    }

    fn profile(&mut self) -> Result<Option<ProfileChoice>, End> {
        match (self.value("--profile")?, self.value("--profile-file")?) {
            (None, None) => Ok(None),
            (Some(name), None) => Ok(Some(ProfileChoice::Name(name.into()))),
            (None, Some(path)) => run::profile_file(std::path::Path::new(&path))
                .map(Some)
                .map_err(End::Arguments),
            (Some(_), Some(_)) => Err(End::Arguments(
                "The command takes one of `--profile` and `--profile-file`.".into(),
            )),
        }
    }

    #[cfg(feature = "faults")]
    fn injected(&mut self) -> Result<Injected, End> {
        let mut faults = Injected::default();
        for (_, fault) in self.values.extract_if(.., |(name, _)| *name == "--fault") {
            faults.add(&fault).map_err(End::Arguments)?;
        }
        Ok(faults)
    }

    #[cfg(not(feature = "faults"))]
    fn injected(&mut self) -> Result<Injected, End> {
        Ok(Injected::default())
    }
}

/// The options of the commands that open the store, with the one a build
/// with faults has.
const FAULT: &[&str] = if cfg!(feature = "faults") {
    &["--fault"]
} else {
    &[]
};

fn runtime() -> Result<tokio::runtime::Runtime, End> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| End::Failed(format!("The runtime cannot be started: {error}.")))
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, End> {
    serde_json::to_string_pretty(value).map_err(|error| End::Failed(error.to_string()))
}

/// Runs the command `arguments` state, and returns the status the process
/// exits with.
pub fn main(arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let given: Result<Vec<String>, OsString> = arguments.map(OsString::into_string).collect();
    let ended = match given {
        Ok(given) => command(given),
        Err(_) => Err(End::Arguments("An argument is not text.".into())),
    };
    match ended {
        Ok(status) => ExitCode::from(status),
        Err(End::Arguments(problem)) => {
            eprintln!("cf-harness: {problem}\n\n{USAGE}");
            ExitCode::from(ARGUMENTS)
        }
        Err(End::Failed(problem)) => {
            eprintln!("cf-harness: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn command(mut given: Vec<String>) -> Result<u8, End> {
    if given.is_empty() {
        return Err(End::Arguments("No command is stated.".into()));
    }
    let name = given.remove(0);
    let with_faults = |values: &[&'static str]| [values, FAULT].concat();
    match name.as_str() {
        "describe" => {
            let values = ["--profile", "--profile-file"];
            describe(Arguments::read(given, &values, &[])?)
        }
        "run" => {
            let values =
                with_faults(&["--profile", "--profile-file", "--session", "--run-manifest"]);
            let flags = ["--keep-open", "--json"];
            run(Arguments::read(given, &values, &flags)?)
        }
        "serve" => {
            let values = with_faults(&["--socket"]);
            serve(Arguments::read(
                given,
                &values,
                &["--stdio", "--console", "--requests"],
            )?)
        }
        "audit" => {
            let mut arguments = Arguments::read(given, &["--signer", "--from"], &[])?;
            let signer = arguments.value("--signer")?;
            let directory = match (arguments.single("directory")?, arguments.value("--from")?) {
                (Some(path), None) | (None, Some(path)) => PathBuf::from(path),
                _ => {
                    return Err(End::Arguments(
                        "The audit needs one export directory.".into(),
                    ));
                }
            };
            let verified = harness_audit::audit(&directory, signer.as_deref())
                .map_err(|finding| End::Failed(finding.to_string()))?;
            println!("{}", json(&verified)?);
            Ok(0)
        }
        "export" => export(Arguments::read(given, &["--session", "--to"], &[])?),
        "auth" => auth(Arguments::read(given, &["--owner"], &["--device"])?),
        "config" => config(Arguments::read(given, INIT, &["--no-key"])?),
        "models" => models(Arguments::read(given, &[], &[])?),
        "whoami" => whoami(Arguments::read(given, &[], &[])?),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(0)
        }
        other => Err(End::Arguments(format!("`{other}` is no command."))),
    }
}

fn describe(mut arguments: Arguments) -> Result<u8, End> {
    let profile = arguments.profile()?;
    let Some(profile) = profile else {
        println!("{}", json(&describe::capabilities())?);
        return Ok(0);
    };
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    let described = runtime()?.block_on(async {
        let service = Service::open(&home, &configuration, &Injected::default())?;
        let grant = Grant::operator(&configuration);
        let params = DescribeParams {
            profile: Some(profile),
            ..DescribeParams::default()
        };
        let described = describe::describe(&service, &grant, params).await;
        service.stop().await?;
        Ok::<_, End>(described)
    })?;
    match described {
        Ok(description) => {
            println!("{}", json(&description)?);
            Ok(0)
        }
        Err(refused) => {
            eprintln!("{}", json(&refused)?);
            Ok(1)
        }
    }
}

/// A runner may declare prompt confidentiality. Credential selection,
/// enforcement and the read ceiling stay with the configured profile.
fn manifest(path: String) -> Result<harness_records::PromptDeclaration, End> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        r#type: String,
        version: u32,
        source: String,
        #[serde(default)]
        cfc: harness_records::PromptDeclaration,
    }
    let path = std::path::Path::new(&path);
    let bytes = crate::private::read(path, crate::private::Exposure::Read)
        .map_err(End::Arguments)?
        .ok_or_else(|| End::Arguments("The run manifest is missing.".into()))?;
    let fields: serde_json::Value = crate::home::parse(path, &bytes).map_err(End::Arguments)?;
    if !fields.is_object()
        || fields.get("cfc").is_some_and(|c| {
            c.as_object()
                .is_none_or(|o| o.keys().any(|k| k != "promptConfidentiality"))
        })
    {
        return Err(End::Arguments(
            "A runner can declare only cfc.promptConfidentiality.".into(),
        ));
    }
    let value: Manifest = crate::home::parse(path, &bytes).map_err(End::Arguments)?;
    // The caller's namespace in the type tag carries no authority.
    let namespace = value
        .r#type
        .strip_prefix("cf-harness.")
        .and_then(|s| s.strip_suffix("-run-manifest"));
    if !namespace
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
        || value.source != "agent-runner"
        || value.version != 1
    {
        return Err(End::Arguments(
            "Expected an agent-runner manifest at version 1.".into(),
        ));
    }
    Ok(value.cfc)
}

fn run(mut arguments: Arguments) -> Result<u8, End> {
    let injected = arguments.injected()?;
    let profile = arguments.profile()?;
    let session = arguments.value("--session")?.map(SessionId);
    let prompt = match arguments.single("prompt")? {
        Some(prompt) if prompt == "-" => {
            Some(std::io::read_to_string(std::io::stdin()).map_err(|error| {
                End::Arguments(format!("Standard input cannot be read: {error}."))
            })?)
        }
        prompt => prompt,
    };
    match (&profile, &session, &prompt) {
        (Some(_), None, Some(_)) | (None, Some(_), _) => {}
        (Some(_), None, None) => {
            return Err(End::Arguments("The command states no prompt.".into()));
        }
        _ => {
            return Err(End::Arguments(
                "The command takes one of a profile and `--session`.".into(),
            ));
        }
    }
    let declaration = arguments
        .value("--run-manifest")?
        .map(manifest)
        .transpose()?;
    let options = run::Options {
        declaration,
        profile,
        session,
        prompt,
        keep_open: arguments.flag("--keep-open"),
        json: arguments.flag("--json"),
        injected,
    };
    let json = options.json;
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    match runtime()?.block_on(run::run(&home, &configuration, options)) {
        Ok(run::Ended { report, problem }) => {
            run::print(&report, json);
            match problem {
                Some(problem) => Err(End::Failed(problem)),
                None => Ok(run::status(&report.outcome)),
            }
        }
        // No run was started: the command stated something the harness
        // could not use (RUN-23).
        Err(run::Stopped::Refused(refused)) => {
            eprintln!(
                "{}",
                serde_json::to_string(&refused).map_err(|error| End::Failed(error.to_string()))?
            );
            Ok(ARGUMENTS)
        }
        Err(run::Stopped::Failed(problem)) => Err(End::Failed(problem)),
        Err(run::Stopped::Interrupted) => Ok(run::INTERRUPTED),
    }
}

/// Returns a future that completes when the process is asked to end. It counts
/// each request from this call on, also one that comes before the first poll.
fn asked_to_end() -> Result<impl Future<Output = ()>, String> {
    use tokio::signal::unix::{SignalKind, signal};
    let listen = |kind| {
        signal(kind).map_err(|error| format!("The process cannot receive signals: {error}."))
    };
    let mut terminate = listen(SignalKind::terminate())?;
    let mut interrupt = listen(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

fn serve(mut arguments: Arguments) -> Result<u8, End> {
    let injected = arguments.injected()?;
    let stdio = arguments.flag("--stdio");
    let console = arguments.flag("--console");
    let requests = arguments.flag("--requests");
    let stated = arguments.value("--socket")?.map(PathBuf::from);
    if arguments.single("option")?.is_some() || (stdio && (stated.is_some() || console)) {
        return Err(End::Arguments(
            "Use `serve [--requests] [--socket PATH] [--console]` or `serve --stdio [--requests]`."
                .into(),
        ));
    }
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    let runtime = runtime()?;
    let ended = runtime.block_on(async {
        let listener = if console {
            Some(crate::console::bind().await?)
        } else {
            None
        };
        let service = Service::open(&home, &configuration, &injected)?;
        service.retain().await?;
        if requests {
            crate::worker::serve(&service, &configuration)?;
        }
        // The runs of the last process are resumed while connections are
        // served. A request that acts on one of their sessions waits for that
        // attempt, and is refused where the session cannot be restored.
        service.spawn({
            let service = service.clone();
            async move {
                if let Err(problem) = service.resume().await {
                    eprintln!("cf-harness: {problem}");
                }
            }
        });
        // The socket and its secret files are removed only at an orderly end.
        let asked_to_end = match asked_to_end() {
            Ok(asked) => asked,
            Err(problem) => {
                service.stop().await?;
                return Err(problem);
            }
        };
        let ended = if stdio {
            let access = Access {
                admission: Admission::Trusted(Grant::standard_io(&configuration)),
                #[cfg(feature = "faults")]
                faults: injected,
            };
            let served = connection::serve(
                service.clone(),
                tokio::io::stdin(),
                tokio::io::stdout(),
                access,
            );
            tokio::select! {
                () = served => Ok(()),
                () = asked_to_end => Ok(()),
                reason = service.failure() => Err(format!("The store failed: {reason}.")),
            }
        } else {
            let path = stated.unwrap_or_else(|| home.socket());
            let path = std::path::absolute(&path).map_err(|error| error.to_string())?;
            let socket = match Socket::bind(&path, &configuration).await {
                Ok(socket) => socket,
                Err(problem) => {
                    service.stop().await?;
                    return Err(problem);
                }
            };
            eprintln!("cf-harness: listening on {}", path.display());
            let pages = async {
                let Some(listener) = listener else {
                    return std::future::pending().await;
                };
                let access = Access {
                    admission: socket.console_admission(),
                    #[cfg(feature = "faults")]
                    faults: injected,
                };
                crate::console::serve(listener, service.clone(), access).await
            };
            let served = socket.serve(
                service.clone(),
                #[cfg(feature = "faults")]
                injected,
            );
            tokio::select! {
                () = pages => Ok(()),
                () = served => Ok(()),
                () = asked_to_end => Ok(()),
                reason = service.failure() => Err(format!("The store failed: {reason}.")),
            }
        };
        let stopped = service.stop().await;
        ended?;
        stopped
    });
    // A read of standard input that waits cannot be stopped, so the runtime
    // does not wait for it.
    runtime.shutdown_background();
    ended?;
    Ok(0)
}

fn export(mut arguments: Arguments) -> Result<u8, End> {
    let session = SessionId(arguments.required("--session")?);
    let directory = PathBuf::from(arguments.required("--to")?);
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    let store = harness_store::Store::open(&home.work_root(&configuration), Default::default())
        .map_err(|error| format!("The store cannot be opened: {error}."))?;
    for file in export::write(&store, &session, &directory)
        .map_err(|problem| format!("The session was not exported: {problem}."))?
    {
        println!("{file}");
    }
    Ok(0)
}

fn auth(mut arguments: Arguments) -> Result<u8, End> {
    let owner = arguments.value("--owner")?;
    let device = arguments.flag("--device");
    let [what, gateway] = &arguments.rest[..] else {
        return Err(End::Arguments(
            "`auth` takes `login`, `key`, or `logout`, and a gateway.".into(),
        ));
    };
    let auth = match what.as_str() {
        "login" => Auth::Login { device },
        "key" if !device => Auth::Key,
        "logout" if !device => Auth::Logout,
        _ => {
            return Err(End::Arguments(format!(
                "`{what}` is no command of `auth` that takes these options."
            )));
        }
    };
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    runtime()?.block_on(sign_in::auth(&home, &configuration, auth, gateway, owner))?;
    Ok(0)
}

/// The options of `config init` that take a value.
const INIT: &[&str] = &[
    "--adapter",
    "--format",
    "--address",
    "--model",
    "--gateway",
    "--profile",
    "--owner",
    "--key-variable",
    "--sign-in-address",
    "--client-id",
    "--fabric",
];

fn init(mut arguments: Arguments) -> Result<u8, End> {
    let options = init::Options {
        adapter: arguments.required("--adapter")?,
        format: arguments.value("--format")?,
        address: arguments.required("--address")?,
        model: arguments.required("--model")?,
        gateway: arguments.value("--gateway")?,
        profile: arguments.value("--profile")?,
        owner: arguments.value("--owner")?,
        key_variable: arguments.value("--key-variable")?,
        no_key: arguments.flag("--no-key"),
        sign_in_address: arguments.value("--sign-in-address")?,
        client_id: arguments.value("--client-id")?,
        fabric: arguments.value("--fabric")?,
    };
    let named = arguments.home.is_some();
    let home = Home::open(arguments.home)?;
    let files = init::Files::new(&home, options).map_err(End::Arguments)?;
    files.write(&home)?;
    println!("Wrote {}", home.configuration_file().display());
    println!("Wrote {}", home.profiles_file().display());
    println!("{}", files.next(named.then(|| home.path())));
    Ok(0)
}

fn person(mut arguments: Arguments) -> Result<u8, End> {
    let profile = arguments.value("--profile")?;
    if !arguments.values.is_empty() || !arguments.flags.is_empty() {
        return Err(End::Arguments(
            "`config person` takes `--profile` and `--home`.".into(),
        ));
    }
    let home = Home::open(arguments.home)?;
    println!("{}", init::name_person(&home, profile)?);
    Ok(0)
}

fn config(arguments: Arguments) -> Result<u8, End> {
    let words: Vec<&str> = arguments.rest.iter().map(String::as_str).collect();
    if words == ["init"] {
        return init(arguments);
    }
    if words == ["person"] {
        return person(arguments);
    }
    if !arguments.values.is_empty() || !arguments.flags.is_empty() {
        return Err(End::Arguments(
            "Only `config init` and `config person` take options other than `--home`.".into(),
        ));
    }
    let home = Home::open(arguments.home)?;
    match &words[..] {
        ["path"] => println!("{}", home.path().display()),
        ["check"] => {
            let configuration = home.configuration()?;
            crate::service::gateways(&home, &configuration)?;
            let profiles = home.profiles()?;
            println!(
                "{} gateways and {} profiles can be used.",
                configuration.gateways.len(),
                profiles.len()
            );
        }
        _ => {
            return Err(End::Arguments(
                "`config` takes `init`, `person`, `check`, or `path`.".into(),
            ));
        }
    }
    Ok(0)
}

fn models(arguments: Arguments) -> Result<u8, End> {
    let home = Home::open(arguments.home)?;
    for (name, gateway) in home.configuration()?.gateways {
        for model in gateway.models.keys() {
            println!("{name} {model}");
        }
    }
    Ok(0)
}

fn whoami(arguments: Arguments) -> Result<u8, End> {
    let home = Home::open(arguments.home)?;
    let configuration = home.configuration()?;
    let gateways = crate::service::gateways(&home, &configuration)?;
    println!("home: {}", home.path().display());
    for line in sign_in::credentials(&gateways, &configuration)? {
        println!("{line}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(given: &[&str]) -> Result<Arguments, End> {
        let given = given
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect();
        Arguments::read(given, &["--profile"], &["--json"])
    }

    #[test]
    fn options_and_the_prompt_are_told_apart() {
        let mut arguments = read(&["--home=/h", "--profile", "main", "--json", "--", "--go"])
            .ok()
            .unwrap();
        assert_eq!(arguments.home, Some("/h".into()));
        assert!(arguments.flag("--json"));
        assert_eq!(arguments.value("--profile").ok().unwrap().unwrap(), "main");
        assert_eq!(arguments.single("prompt").ok().unwrap().unwrap(), "--go");
    }

    #[test]
    fn an_option_that_is_unknown_repeated_or_without_its_value_is_refused() {
        assert!(read(&["--fast"]).is_err());
        assert!(read(&["--profile"]).is_err());
        assert!(read(&["--json=yes"]).is_err());
        let mut twice = read(&["--profile", "a", "--profile", "b"]).ok().unwrap();
        assert!(twice.value("--profile").is_err());
        let mut words = read(&["two", "words"]).ok().unwrap();
        assert!(words.single("prompt").is_err());
    }
}
