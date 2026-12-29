//! Prints JSON replies and translates protocol outcomes into process statuses.

#![deny(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod agent;
#[cfg(not(target_arch = "wasm32"))]
mod bundle;
#[cfg(not(target_arch = "wasm32"))]
mod completion;
#[cfg(not(target_arch = "wasm32"))]
#[allow(unsafe_code)]
#[path = "../../compiler/src/confinement.rs"]
mod confinement;
#[cfg(not(target_arch = "wasm32"))]
mod host;
#[cfg(not(target_arch = "wasm32"))]
mod index;
#[cfg(not(target_arch = "wasm32"))]
mod install;
#[cfg(not(target_arch = "wasm32"))]
mod source;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../../compiler/src/worker.rs"]
mod worker;

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
mod args;
#[cfg(not(target_arch = "wasm32"))]
mod keys;
#[cfg(not(target_arch = "wasm32"))]
mod releases;
#[cfg(not(target_arch = "wasm32"))]
mod retire;
#[cfg(not(target_arch = "wasm32"))]
mod revisions;
#[cfg(not(target_arch = "wasm32"))]
mod session;
#[cfg(not(target_arch = "wasm32"))]
mod space;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/support/surface.rs"]
mod surface;
#[cfg(not(target_arch = "wasm32"))]
mod tests_command;
#[cfg(not(target_arch = "wasm32"))]
mod verify;

#[cfg(not(target_arch = "wasm32"))]
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

#[cfg(not(target_arch = "wasm32"))]
use clap::Parser;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_client::{
    Address, Client, ClientConfig, ClientError, Failure, Id, Read, Result, fixed, parse_lenient,
    random, usage,
};
#[cfg(not(target_arch = "wasm32"))]
use serde_json::{Value, json};

#[cfg(not(target_arch = "wasm32"))]
use args::{Cli, Command, View};

#[cfg(not(target_arch = "wasm32"))]
fn code(reply: &Value) -> u8 {
    match reply["status"].as_str() {
        Some(
            "committed" | "checked" | "found" | "described" | "first" | "journal" | "identity"
            | "retired" | "verified",
        ) => 0,
        Some("usage") => 2,
        Some("refused") => match reply["class"].as_str() {
            Some("invalid") => 20,
            Some("not-found") => 21,
            Some("expired") => 22,
            Some("dependency") => 23,
            Some("handler") => 24,
            Some("policy") => 25,
            Some("guard") => 26,
            Some("evidence") => 27,
            Some("budget") => 28,
            Some("unavailable") => 29,
            Some("role") => 30,
            Some("session") => 31,
            Some("unsupported") => 32,
            _ => 3,
        },
        Some("rejected") => 4,
        Some("undisclosed") => 5,
        Some("withheld") => 6,
        Some("busy") => 7,
        Some("admitted" | "not-recorded") => 8,
        Some("fault") => 9,
        Some("plan-changed") => 10,
        Some("not-found") => 11,
        Some("no-source") => 12,
        Some("unknowable") => 13,
        Some("fresh-gesture-required") => 14,
        Some("incomplete") => 15,
        Some("uncertain") => 16,
        _ => 1,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn address(text: &str) -> Result<Address> {
    Ok(parse_lenient(text, None).map_err(|_| usage("Invalid address"))?)
}

#[cfg(not(target_arch = "wasm32"))]
fn view(v: &View) -> Result<Read> {
    Ok(Read {
        count: v.count,
        after: v.after.as_deref().map(fixed).transpose()?,
        projection: v.projection.clone(),
        parameters: v
            .parameters
            .as_deref()
            .map(hex::decode)
            .transpose()
            .map_err(|_| usage("Expected hex parameters"))?
            .unwrap_or_default(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
async fn read_view(client: &mut Client, v: &View) -> Result<Value> {
    let target = address(&v.address)?;
    if v.named {
        client.read_named(&target, view(v)?).await
    } else {
        client.read(&target, view(v)?).await
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn follow_view(
    client: Client,
    v: &View,
    emit: impl FnMut(Value) -> Result<()>,
) -> Result<()> {
    let target = address(&v.address)?;
    if v.named {
        client.follow_named(&target, view(v)?, emit).await
    } else {
        client.follow(&target, view(v)?, emit).await
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn confirm(terms: &Value, allow_redirected_prompt: bool) -> Result<bool> {
    if !io::stdin().is_terminal() || (!allow_redirected_prompt && !io::stderr().is_terminal()) {
        return Ok(false);
    }
    eprintln!("Review the following action\n{terms:#}");
    if matches!(terms["verb"].as_str(), Some("grant" | "invite")) {
        eprintln!("The recipient may read everything available to space members.");
    }
    eprint!("Type yes to confirm > ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim_end() == "yes")
}

#[cfg(not(target_arch = "wasm32"))]
fn event_id(cli: &Cli) -> Result<Id> {
    cli.event_id.as_deref().map_or_else(random, fixed)
}

#[cfg(not(target_arch = "wasm32"))]
async fn run(cli: Cli) -> Result<Value> {
    use Command::*;
    match &cli.command {
        Init(init) => return host::init(init, false),
        Serve(serve) => return host::serve(serve).await,
        Dev(dev) => return host::dev(&cli, dev).await,
        Keygen {
            path,
            from_recovery_phrase: false,
        } => return Ok(json!({"status":"identity","did":keys::generate(path)?})),
        Keygen {
            path,
            from_recovery_phrase: true,
        } => {
            // A terminal would show the words as they are typed, and keep them.
            if io::stdin().is_terminal() {
                return Err(usage("Pipe the recovery phrase on standard input").into());
            }
            return Ok(json!({"status":"identity","did":keys::restore(path, io::stdin())?}));
        }
        Completion { shell } => {
            io::stdout().write_all(&completion::script(*shell))?;
            return Ok(Value::Null);
        }
        RecoveryPhrase => return keys::recovery_phrase(cli.key.as_deref()),
        Verify(command) => return verify::run(command, io::stdin().lock()),
        Index(args) => return index::run(&cli, args).await,
        Identity { action: None } => {
            return Ok(
                json!({"status":"identity","did":keys::signer(cli.key.as_deref())?.did().as_str()}),
            );
        }
        _ => (),
    }
    if let WakeFollowers { source, lineage } = &cli.command {
        if cli.branch.is_some() {
            return Err(usage("This command does not accept --branch").into());
        }
        let endpoint = cli
            .server
            .as_deref()
            .ok_or_else(|| usage("Set --server or CF_SERVER"))?;
        let credentials = keys::credentials(&cli)?;
        return Client::wake_followers(endpoint, &credentials, &address(source)?, fixed(lineage)?)
            .await;
    }
    let path = cli
        .journal_dir
        .clone()
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cf/journal")))
        .ok_or_else(|| usage("Specify --journal-dir"))?;
    let journal = commonfabric_core_client::Journal(path);
    if let Journal { pending } = cli.command {
        return Ok(json!({"status":"journal","entries":journal.list(pending)?}));
    }
    // A session with a scope reads a space outside it as missing.
    if matches!(cli.command, Identity { action: Some(_) })
        && (cli.scope.is_some() || !cli.delegation.is_empty())
    {
        return Err(usage("This command does not accept --scope or --delegation").into());
    }
    if cli.branch.is_some()
        && matches!(
            cli.command,
            Agent(_)
                | Home(_)
                | Create { .. }
                | Source { .. }
                | Outcome { .. }
                | Replay { .. }
                | Preview { .. }
                | Redeem(_)
                | Delegation(_)
                | Identity { .. }
                | Publish { .. }
                | Retract { .. }
                | Deprecate { .. }
                | HandOver { .. }
                | Unfollow { .. }
        )
    {
        return Err(usage("This command does not accept --branch").into());
    }
    // The host of a session asks with `pending`. One entry that cannot be read
    // must not keep the session from starting.
    if let Session(options) = cli.command {
        return tokio::task::LocalSet::new()
            .run_until(session::run(cli, options, journal))
            .await;
    }
    for pending in journal.list(true)? {
        eprintln!("Pending event {}", pending["client_event_id"])
    }
    let endpoint = cli
        .server
        .as_deref()
        .ok_or_else(|| usage("Set --server or CF_SERVER"))?;
    let mut client = Client::connect_waiting(
        endpoint,
        keys::credentials(&cli)?,
        journal,
        cli.branch,
        ClientConfig::default(),
    )
    .await?;
    let mut review = |terms: &Value| confirm(terms, cli.confirm_stdin);
    match &cli.command {
        Test { .. }
        | Keygen { .. }
        | Identity { action: None }
        | Completion { .. }
        | RecoveryPhrase
        | Journal { .. }
        | Index(_)
        | Session(_)
        | Verify(_)
        | WakeFollowers { .. } => {
            unreachable!()
        }
        Create { home, root } => {
            client
                .create(
                    *home,
                    root.as_deref().map(fixed).transpose()?,
                    event_id(&cli)?,
                )
                .await
        }
        Identity {
            action: Some(args::Identity::Retire { confirm }),
        } => retire::run(&mut client, confirm).await,
        Agent(action) => agent::run(&mut client, &cli, action, &mut review).await,
        Home(args::Home::Setup { entry, lock }) => {
            install::home(&mut client, entry.as_deref(), lock.as_deref(), true).await
        }
        Save(s) | Check(s) => install::save(&mut client, &cli, s).await,
        Source { space, plan_hash } => client.source(&address(space)?, fixed(plan_hash)?).await,
        Resolve { address: a } => client.resolve(&address(a)?).await,
        Describe { address: a } => client.describe(&address(a)?).await,
        Read(v) => read_view(&mut client, v).await,
        Follow(f) if f.lineage.is_none() && !f.standing => {
            if f.mode.is_some() || f.hold_ms.is_some() || f.keep_source {
                return Err(usage("Provide a lineage or --standing for release settings").into());
            }
            let v = &f.view;
            follow_view(client, v, |value| {
                writeln!(io::stdout(), "{value}")?;
                io::stdout().flush()?;
                Ok(())
            })
            .await?;
            Ok(Value::Null)
        }
        Publish { .. }
        | Retract { .. }
        | Deprecate { .. }
        | HandOver { .. }
        | Follow(_)
        | Unfollow { .. }
        | Apply { .. }
        | Publications { .. }
        | Releases { .. }
        | Follows { .. } => releases::run(&mut client, &cli).await,
        Call { address: a, args } => {
            client
                .call(&address(a)?, args.clone(), event_id(&cli)?, &mut review)
                .await
        }
        Outcome {
            id,
            space: Some(space),
            target: Some(target),
        } => {
            client
                .query(&address(space)?, fixed(target)?, fixed(id)?)
                .await
        }
        Outcome { id, .. } => client.outcome(fixed(id)?).await,
        Replay { id } => client.replay(fixed(id)?).await,
        Preview { invitation: i, .. } | Redeem(i) => {
            let instance = address(&i.space_instance)?;
            let secret = i
                .secret
                .as_ref()
                .map(hex::decode)
                .transpose()
                .map_err(|_| usage("Expected hex secret"))?;
            if matches!(cli.command, Preview { .. }) {
                client.preview(&instance, fixed(&i.id)?, secret).await
            } else {
                client
                    .redeem(&instance, fixed(&i.id)?, secret, event_id(&cli)?)
                    .await
            }
        }
        _ => space::run(&mut client, &cli, &mut review).await,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::CompileWorker {
        memory_bytes,
        cpu_seconds,
        check_types,
    } = cli.command
    {
        return match worker::run(memory_bytes, cpu_seconds, check_types) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Command::Test {
        paths,
        root,
        seed,
        json,
        store_dir,
    } = cli.command
    {
        return tests_command::run(&paths, root.as_deref(), seed, json, store_dir.as_deref());
    }
    if matches!(cli.command, Command::Serve(_) | Command::Dev(_)) {
        #[allow(unsafe_code)]
        // SAFETY: startup is single-threaded, before SQLite or Tokio starts.
        unsafe {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            commonfabric_core_store::allocator::configure();
            commonfabric_core_store::binding::configure_sqlite().expect("Configure SQLite");
        }
        return commonfabric_core_server::launch::runtime()
            .expect("server runtime")
            .block_on(finish(cli));
    }
    client_main(cli)
}

/// The reply that reports an error: the deployment's own reply when it gave
/// one, such as `closing`, then `unreachable` when no connection to the
/// deployment carried the request to an answer, and `error` otherwise.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn failure(error: Box<dyn std::error::Error + Send + Sync>) -> Value {
    match error.downcast::<Failure>() {
        Ok(failure) => failure.0,
        Err(error) => {
            let message = error.to_string();
            let error = ClientError::classify(error);
            let status = if error.is_unreachable() || error.is_timeout() {
                "unreachable"
            } else {
                "error"
            };
            json!({"status":status,"message":message})
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main(flavor = "current_thread")]
async fn client_main(cli: Cli) -> ExitCode {
    finish(cli).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn finish(cli: Cli) -> ExitCode {
    let text = matches!(cli.command, Command::Preview { text: true, .. });
    let result = run(cli).await.unwrap_or_else(failure);
    if result.is_null() {
        return ExitCode::SUCCESS;
    }
    if text && let Some(terms) = result.get("preview") {
        println!("Issuer {}", terms["issuer"].as_str().unwrap_or_default());
        for (key, label) in [
            ("space_name", "Space name supplied by issuer"),
            ("inviter_name", "Inviter name supplied by issuer"),
            ("note", "Note from issuer"),
        ] {
            if let Some(value) = terms[key].as_str() {
                println!("{label} {value:?}");
            }
        }
        println!("Role {}", terms["role"].as_str().unwrap_or_default());
        println!("Expires (Unix ms) {}", terms["expires_at_ms"]);
        if let Some(root) = terms["root_lineage"].as_str() {
            println!("Root lineage {root}");
        }
    } else {
        println!("{result}");
    }
    ExitCode::from(code(&result))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_distinguish_outcomes_and_all_refusal_classes() {
        let mut codes = std::collections::BTreeSet::new();
        for status in [
            "unknowable",
            "fresh-gesture-required",
            "committed",
            "error",
            "usage",
            "refused",
            "rejected",
            "undisclosed",
            "withheld",
            "busy",
            "admitted",
            "fault",
            "plan-changed",
            "not-found",
            "no-source",
            "incomplete",
            "uncertain",
        ] {
            assert!(codes.insert(code(&json!({"status":status}))));
        }
        for class in [
            "invalid",
            "not-found",
            "expired",
            "dependency",
            "handler",
            "policy",
            "guard",
            "evidence",
            "budget",
            "unavailable",
            "role",
            "session",
            "unsupported",
        ] {
            assert!(codes.insert(code(&json!({"status":"refused","class":class}))));
        }
    }
}
