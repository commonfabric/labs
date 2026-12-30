//! The CLI grammar keeps local, source, read and verb arguments separate.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use commonfabric_core_client::LockEdit;
use serde_json::Value;

#[derive(Parser)]
#[command(
    name = "cf",
    about = "Run a row server, manage spaces and test patterns.",
    after_help = "For save and check, use --lock FILE --update-lock with repeatable --rename SECTION:OLD=NEW or --retire SECTION:NAME to confirm PLAN-11 changes."
)]
pub struct Cli {
    /// Deployment WebSocket origin
    #[arg(long, global = true, env = "CF_SERVER")]
    pub server: Option<String>,
    /// Raw 32-byte seed or 64 hex digits
    #[arg(long, global = true, env = "CF_KEY_FILE")]
    pub key: Option<PathBuf>,
    /// Pin the deployment DID
    #[arg(long, global = true, env = "CF_DEPLOYMENT")]
    pub deployment: Option<String>,
    /// Signed binary link, in issuer-to-signer order
    #[arg(long, global = true)]
    pub delegation: Vec<PathBuf>,
    /// JSON scope with optional role, spaces, verbs, reads and further
    #[arg(long, global = true)]
    #[arg(value_parser=parse_json)]
    pub scope: Option<Value>,
    /// Local request and receipt directory
    #[arg(long, global = true, env = "CF_JOURNAL")]
    pub journal_dir: Option<PathBuf>,
    /// Select a branch by number for reads, calls, checks and saves
    #[arg(long, global = true)]
    pub branch: Option<u64>,
    /// Fresh event identifier in hex
    #[arg(long, global = true)]
    pub event_id: Option<String>,
    /// Allow a redirected review prompt while reading yes from a terminal
    #[arg(long, global = true)]
    pub confirm_stdin: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct Install {
    pub space: String,
    pub entry: PathBuf,
    /// Require a new lineage
    #[arg(
        long,
        conflicts_with = "revision",
        required_unless_present_any = ["revision", "lock", "watch"]
    )]
    pub first: bool,
    /// Require this lineage revision and the corresponding lock. Defaults to
    /// the revision recorded beside the lock
    #[arg(long, visible_alias = "expect-revision", requires = "lock")]
    pub revision: Option<u64>,
    /// Keep refusal summaries in the JSON result only
    #[arg(long)]
    pub json: bool,
    /// Bundle root, defaulting to the entry directory
    #[arg(long)]
    pub root: Option<PathBuf>,
    /// Read the compiler lock, and after a committed save write it and record
    /// the revision in FILE.revisions
    #[arg(long)]
    pub lock: Option<PathBuf>,
    /// Allow the compiler to update the supplied lock
    #[arg(long, requires = "lock")]
    pub update_lock: bool,
    /// Keep a declaration ID under a new name (repeatable)
    #[arg(long, value_name = "SECTION:OLD=NEW", value_parser = parse_rename, requires = "update_lock", conflicts_with = "watch")]
    pub rename: Vec<LockEdit>,
    /// Reserve a removed declaration ID permanently (repeatable)
    #[arg(long, value_name = "SECTION:NAME", value_parser = parse_retirement, requires = "update_lock", conflicts_with = "watch")]
    pub retire: Vec<LockEdit>,
    /// Save again when a source module changes
    #[arg(long, conflicts_with = "event_id")]
    pub watch: bool,
}

fn parse_retirement(value: &str) -> Result<LockEdit, String> {
    let (section, name) = value
        .split_once(':')
        .filter(|(section, name)| !section.is_empty() && !name.is_empty())
        .ok_or("Expected SECTION:NAME")?;
    Ok(LockEdit {
        section: section.into(),
        name: name.into(),
        rename_to: None,
    })
}

fn parse_rename(value: &str) -> Result<LockEdit, String> {
    let (from, to) = value
        .split_once('=')
        .filter(|(_, to)| !to.is_empty())
        .ok_or("Expected SECTION:OLD=NEW")?;
    Ok(LockEdit {
        rename_to: Some(to.into()),
        ..parse_retirement(from)?
    })
}

#[derive(Args)]
pub struct View {
    pub address: String,
    #[arg(long)]
    pub count: Option<u32>,
    #[arg(long)]
    pub after: Option<String>,
    #[arg(long, value_delimiter = ',')]
    pub projection: Option<Vec<u32>>,
    /// Print declared field names and string literal values in edits
    #[arg(long)]
    pub named: bool,
    /// ABI view parameters in hex
    #[arg(long)]
    pub parameters: Option<String>,
}

#[derive(Args, Clone, Copy)]
pub struct SessionOptions {
    /// Start without a connection, and replace one that is lost. Requires a
    /// pinned deployment
    #[arg(long)]
    pub recover: bool,
    /// Let the host relay a person's decision about a reviewed action
    #[arg(long)]
    pub relay_review: bool,
}

#[derive(Args)]
pub struct Invitation {
    pub space_instance: String,
    pub id: String,
    #[arg(long)]
    pub secret: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
#[repr(u8)]
pub enum Role {
    Sender,
    Reader,
    Writer,
    Owner,
}

#[derive(Subcommand)]
pub enum Delegation {
    /// Sign a link, save it privately and request recording in the home space
    Issue {
        home: String,
        delegate: String,
        /// Absolute Unix time in milliseconds for a device or agent link.
        /// An agent link lasts 30 days by default.
        #[arg(long, required_unless_present_any = ["no_expiry", "acts_for"])]
        expires: Option<u64>,
        /// Give a person full control of a new profile until revocation.
        /// Verify access before discarding the profile key.
        #[arg(long, conflicts_with_all = ["expires", "acts_for", "grant_scope"])]
        no_expiry: bool,
        #[arg(long)]
        acts_for: bool,
        #[arg(long)]
        #[arg(value_parser=parse_json)]
        grant_scope: Option<Value>,
        #[arg(long)]
        out: PathBuf,
    },
    /// Read the recorded delegations
    List { home: String },
    /// Sign a revocation for a link ID or delegate DID
    Revoke { home: String, id: String },
}

/// One of the caller's own agent requests.
#[derive(Args)]
pub struct AgentRequest {
    /// Request ID, as `cf agent ls` prints it
    pub id: String,
    /// The queue's instance address, for a request the home does not list
    #[arg(long, value_hint = clap::ValueHint::Url)]
    pub queue: Option<String>,
}

#[derive(Subcommand)]
pub enum Agent {
    /// List your agent requests
    Ls {
        /// List your requests in this queue instance instead of the home's
        #[arg(long, value_hint = clap::ValueHint::Url)]
        queue: Option<String>,
    },
    /// Show one of your requests with its prompt, progress and result
    Show(AgentRequest),
    /// Stop a waiting or running request, for good
    Cancel(AgentRequest),
    /// Delete a completed or canceled request with its prompt and result
    Remove(AgentRequest),
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Audience {
    Members,
    Everyone,
}

/// What a runtime update may do to a pattern.
#[derive(Clone, Copy, PartialEq, ValueEnum)]
pub enum RuntimeUpdates {
    /// Withdraw an owner's statement. One in the pattern's source stays.
    Allow,
    /// It may not make a label, a writer list or a check less strict.
    NeverRelax,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Mode {
    Auto,
    Review,
}

#[derive(Args)]
pub struct Follow {
    #[command(flatten)]
    pub view: View,
    /// Release lineage in hex. Omit for view streaming or --standing
    #[arg(requires_all=["source","publisher","mode","hold_ms"], conflicts_with_all=["standing","count","after","projection","parameters","named"])]
    pub lineage: Option<String>,
    #[arg(long, requires = "lineage")]
    pub source: Option<String>,
    #[arg(long, requires = "lineage")]
    pub publisher: Option<String>,
    /// Follow patterns brought in by reference
    #[arg(long,requires_all=["mode","hold_ms"], conflicts_with_all=["count","after","projection","parameters","named"])]
    pub standing: bool,
    #[arg(long)]
    pub mode: Option<Mode>,
    #[arg(long)]
    pub hold_ms: Option<u64>,
    #[arg(long)]
    pub keep_source: bool,
}

#[derive(Subcommand)]
pub enum Identity {
    /// Delete each space the home lists that nobody else can read, then the
    /// home, with consent given in advance and nobody present
    Retire {
        /// The signing key's DID, to confirm which identity is retired
        #[arg(long)]
        confirm: String,
    },
}

#[derive(Subcommand)]
pub enum Home {
    /// Create the authenticated principal's home and install its root
    #[command(alias = "create")]
    Setup {
        /// Use the bundled Home when no entry is supplied
        entry: Option<PathBuf>,
        #[arg(long)]
        lock: Option<PathBuf>,
    },
}

#[derive(Args)]
pub struct Init {
    pub dir: PathBuf,
    /// A key file or creator DID. Repeat for multiple creators
    #[arg(long, value_hint = clap::ValueHint::AnyPath)]
    pub creator_key: Vec<String>,
    #[arg(long, default_value_t = 8)]
    pub creator_limit: usize,
    #[arg(long)]
    pub any_creator_limit: Option<usize>,
    #[arg(long, default_value = "127.0.0.1:8090")]
    pub listen: std::net::SocketAddr,
}

#[derive(Args)]
pub struct Serve {
    #[arg(default_value = ".")]
    pub dir: PathBuf,
    #[arg(long)]
    pub config: Option<PathBuf>,
    #[arg(long)]
    pub assets: Option<PathBuf>,
    #[arg(long)]
    pub listen: Option<std::net::SocketAddr>,
    #[arg(long)]
    pub dev_reload: bool,
    #[arg(long, value_parser = ["isolated", "in-process"])]
    pub compile_mode: Option<String>,
    #[arg(long)]
    pub dev_origin: Vec<String>,
}

#[derive(Args)]
pub struct Dev {
    /// Issue a delegation to a local agent
    #[arg(long)]
    pub agent: bool,
    #[arg(long, default_value_t = 8090)]
    pub port: u16,
    #[arg(long)]
    pub dir: Option<PathBuf>,
    #[arg(long)]
    pub home_entry: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Channel {
    Beta,
    Stable,
}

#[derive(Args)]
pub struct IndexArgs {
    /// Pattern index base URL
    #[arg(long, env = "CF_INDEX_URL", default_value = crate::index::DEFAULT_INDEX, value_hint = clap::ValueHint::Url)]
    pub index: String,
    /// Provenance log, defaulting to ~/.cf/index/provenance.json
    #[arg(long, env = "CF_INDEX_PROVENANCE")]
    pub provenance: Option<PathBuf>,
    #[command(subcommand)]
    pub command: IndexCommand,
}

#[derive(Subcommand)]
pub enum IndexCommand {
    /// Print the signing key's DID and open the index's Google enroll page for it
    Enroll {
        /// Print the enroll URL without opening a browser
        #[arg(long)]
        no_open: bool,
    },
    /// Search shared patterns
    Search {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Print a shared version's source and record it as a parent of a bundle directory
    Read {
        /// A pseudonym, PSEUDONYM@NUMBER or a link
        reference: String,
        /// Bundle directory the version feeds into, defaulting to the current one
        #[arg(long)]
        into: Option<PathBuf>,
    },
    /// Copy a shared version into a new directory, without its lineage, and record it as a parent
    Take {
        /// A pseudonym, PSEUDONYM@NUMBER or a link
        reference: String,
        dir: PathBuf,
    },
    /// Share one bundle with the index, naming the versions it came from
    Share {
        entry: PathBuf,
        /// The lock a save wrote, which names the lineage
        #[arg(long)]
        lock: PathBuf,
        /// Bundle root, defaulting to the entry directory
        #[arg(long)]
        root: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: String,
        /// Hashtag (repeatable)
        #[arg(long)]
        tag: Vec<String>,
        #[arg(long)]
        channel: Option<Channel>,
        /// A further parent as PSEUDONYM@NUMBER (repeatable)
        #[arg(long)]
        parent: Vec<String>,
        /// Share for a brand, as an index admin
        #[arg(long)]
        brand: Option<String>,
    },
    /// List the versions recorded as parents of a bundle directory
    Parents { dir: Option<PathBuf> },
}

#[derive(Subcommand)]
pub enum Command {
    /// List, read, cancel and remove your agent requests
    #[command(subcommand)]
    Agent(Agent),
    /// Share, find and take patterns through the pattern index
    Index(IndexArgs),
    /// Start a loopback server and set up the developer's home
    Dev(Dev),
    /// Write a private deployment seed, configuration and creation policy
    Init(Init),
    /// Run a deployment from its directory or configuration file
    Serve(Serve),
    #[command(hide = true)]
    CompileWorker {
        #[arg(default_value_t = 256 << 20)]
        memory_bytes: usize,
        #[arg(long)]
        cpu_seconds: Option<u32>,
        #[arg(long)]
        check_types: bool,
    },
    /// Manage the signed-in person's home
    #[command(subcommand)]
    Home(Home),
    /// Compile and run local pattern tests in isolated spaces
    Test {
        /// Test directories or individual .test.ts and .test.tsx modules
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
        /// Resolve each test and its imports inside this bundle root
        #[arg(long, value_name = "DIR", value_hint = clap::ValueHint::DirPath)]
        root: Option<PathBuf>,
        /// Reproduce principal keys and batch logs
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Print a single machine-readable report
        #[arg(long)]
        json: bool,
        /// Keep each test's SQLite store under this directory
        #[arg(long, value_name = "DIR")]
        store_dir: Option<PathBuf>,
    },
    /// Generate a private seed, or restore one from a recovery phrase, and print its DID
    Keygen {
        path: PathBuf,
        /// Write the seed that the recovery phrase on standard input encodes
        #[arg(long)]
        from_recovery_phrase: bool,
    },
    /// Print a script that completes cf's commands, flags and fixed values
    Completion { shell: Shell },
    /// Print the signing key’s DID, or retire its identity
    #[command(visible_alias = "id")]
    Identity {
        #[command(subcommand)]
        action: Option<Identity>,
    },
    /// Print the signing key’s DID and the 24 words that restore it
    RecoveryPhrase,
    /// Sign a genesis and create a space
    Create {
        #[arg(long)]
        home: bool,
        #[arg(long)]
        root: Option<String>,
    },
    /// Compile and install the entry module and its imports
    Save(Install),
    /// Report compile diagnostics and proposed changes without installing
    Check(Install),
    /// Fetch the saved source bundle for a plan hash
    Source { space: String, plan_hash: String },
    /// Find the canonical address and target kind
    Resolve { address: String },
    /// List visible exports, argument types and requirements
    Describe { address: String },
    /// Read one window of a view
    Read(View),
    /// Multiplex JSON line requests over one signed connection
    Session(SessionOptions),
    /// Stream a view, follow a publisher's lineage or record a standing follow
    Follow(Follow),
    /// Sign and publish the running compile
    Publish {
        space: String,
        lineage: String,
        /// Required on the first release only
        #[arg(long)]
        audience: Option<Audience>,
        #[arg(long, default_value_t = 0)]
        base: u64,
        #[arg(long)]
        offer_source: bool,
    },
    /// Sign a retraction of a release number
    Retract {
        space: String,
        lineage: String,
        number: u64,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// Sign a deprecation with an optional replacement pointer and map
    Deprecate {
        space: String,
        lineage: String,
        #[arg(long)]
        note: String,
        #[arg(long, requires = "replacement_lineage")]
        replacement_source: Option<String>,
        #[arg(long, requires = "replacement_source")]
        replacement_lineage: Option<String>,
        /// JSON object containing publisher, number, sinks and verbs
        #[arg(long,requires="replacement_source",value_parser=parse_json)]
        replacement_map: Option<Value>,
    },
    /// Transfer publication to the successor DID
    HandOver {
        space: String,
        lineage: String,
        successor: String,
    },
    /// Withdraw a lineage or standing follow
    Unfollow {
        space: String,
        #[arg(required_unless_present = "standing", conflicts_with = "standing")]
        lineage: Option<String>,
        #[arg(long)]
        standing: bool,
    },
    /// Immediately apply a release or a replacement map as the owner
    Apply {
        space: String,
        lineage: String,
        #[arg(
            required_unless_present = "deprecation",
            conflicts_with = "deprecation"
        )]
        number: Option<u64>,
        /// Digest of the signed deprecation
        #[arg(long)]
        deprecation: Option<String>,
    },
    /// List publication heads
    Publications { space: String },
    /// Read a lineage's signed publication history
    Releases { space: String, lineage: String },
    /// List active and ended follows and upgrade records
    Follows { space: String },
    /// Ask this deployment's operator endpoint to wake following spaces
    WakeFollowers { source: String, lineage: String },
    /// Invoke a verb with a JSON argument record
    Call {
        address: String,
        #[arg(default_value = "{}")]
        #[arg(value_parser=parse_json)]
        args: Value,
    },
    /// Query the recorded outcome of a verb by event ID
    Outcome {
        id: String,
        #[arg(long, requires = "target")]
        space: Option<String>,
        #[arg(long, requires = "space")]
        target: Option<String>,
    },
    /// Resend the original journaled request within its retry window
    Replay { id: String },
    /// List local events and their receipts
    Journal {
        #[arg(long)]
        pending: bool,
    },
    /// Create an instance with optional JSON input bindings
    Instantiate {
        space: String,
        lineage: String,
        /// JSON object keyed by input name or ID. Use [] for an empty collection.
        /// Use a full instance address for an instance reference.
        #[arg(long, default_value = "{}")]
        #[arg(value_parser=parse_json)]
        bindings: Value,
        #[arg(long)]
        root: bool,
    },
    /// Designate an existing instance of the space's genesis root lineage
    SetRoot {
        #[arg(value_hint = clap::ValueHint::Url)]
        space: String,
        #[arg(value_hint = clap::ValueHint::Url)]
        instance: String,
    },
    /// Change one input binding by numeric ID
    Bind {
        space: String,
        instance: String,
        input: u32,
        /// JSON value. An instance reference takes a quoted instance address.
        #[arg(value_parser=parse_json)]
        value: Value,
    },
    /// Remove an instance
    Remove { space: String, instance: String },
    /// State whether an update of the runtime may loosen a pattern
    RuntimeUpdates {
        space: String,
        lineage: String,
        setting: RuntimeUpdates,
    },
    /// Forget a lineage with no remaining instances
    Forget { space: String, lineage: String },
    /// Read the lineage catalog
    Lineages { space: String },
    /// Read the instance catalog
    Instances { space: String },
    /// Read space history
    History { space: String },
    /// List branches
    Branches { space: String },
    /// Create a branch at a history position
    Branch { space: String, position: u64 },
    /// Merge a branch by number
    Merge { space: String, id: u64 },
    /// Discard a branch by number
    Discard { space: String, id: u64 },
    /// Undo an event by client event ID
    Undo {
        space: String,
        event: String,
        #[arg(long)]
        sender: Option<String>,
    },
    /// Restore the space at a history position
    Recover { space: String, position: u64 },
    /// Review deletion of the entire space
    Delete { space: String },
    /// Read the member list
    Members { space: String },
    /// Review granting a role to a DID or everyone
    Grant {
        space: String,
        subject: String,
        role: Role,
    },
    /// Review revoking a grant
    Revoke { space: String, subject: String },
    /// End your membership
    Leave { space: String },
    /// Bind a name to a row
    Name {
        space: String,
        name: String,
        entity: String,
    },
    /// Release a name
    Unname { space: String, name: String },
    /// List named entities
    Names { space: String },
    /// Review an invitation with expiry in Unix milliseconds
    Invite {
        space: String,
        role: Role,
        #[arg(long)]
        expires: u64,
        #[arg(long, default_value_t = 1)]
        uses: u32,
        #[arg(long, default_value = "")]
        note: String,
        /// Space name to claim in the preview (at most 200 characters)
        #[arg(long)]
        space_name: Option<String>,
        /// Inviter name to claim beside your principal (at most 200 characters)
        #[arg(long)]
        inviter_name: Option<String>,
        #[arg(long)]
        addressee: Option<String>,
        #[arg(long)]
        secret: Option<String>,
    },
    /// Withdraw an invitation by ID
    Withdraw { space: String, id: String },
    /// Read an invitation using the issuer’s space instance address
    Preview {
        #[command(flatten)]
        invitation: Invitation,
        /// Print readable terms instead of the JSON reply
        #[arg(long, conflicts_with = "json")]
        text: bool,
        /// Print the JSON reply with decoded preview terms (default)
        #[arg(long)]
        json: bool,
    },
    /// Accept an invitation using the issuer’s space instance address
    Redeem(Invitation),
    #[command(subcommand)]
    /// Manage signed delegations in the home space
    Delegation(Delegation),
    #[command(subcommand)]
    /// Verify signed records from standard input, without a key or a connection
    Verify(Verify),
}

#[derive(Subcommand)]
pub enum Verify {
    /// Verify a server's description and print what it signed
    Description {
        /// The host and port that the description was fetched from
        #[arg(value_hint = clap::ValueHint::Hostname)]
        authority: String,
        /// DID of the deployment that must have signed it
        deployment: String,
    },
    /// Verify the release histories of a stream of JSON listings
    Releases,
}

fn parse_json(s: &str) -> Result<Value, String> {
    serde_json::from_str(s).map_err(|error| error.to_string())
}
