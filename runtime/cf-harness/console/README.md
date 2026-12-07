# cf-harness console

Type a task, watch the harness work, open what it built — and read what the run
left behind when the feed's elided summaries are not enough. One Deno HTTP
server holding one in-process interactive chat service, and two Lit pages
reading its events over Server-Sent Events: the console itself, and the live
pane a host embeds to show one session working.

Opening research appears in the live pane as “Orienting: working out what is
already available,” with elapsed time until it completes, fails, or is canceled.

A completed turn that names a piece keeps its reference for a bare follow-up in
the same session, including after restart. Explicit attachments select the new
turn's inputs; `inputCells: []` attaches none and clears the retained target on
successful completion without naming a piece. Omission or `null` keeps the bare
follow-up behavior. A `pending: true` output declared by the piece's top-level
result schema prevents naming it as a ready page, and data-only probes stay
unnamed. Reread the same piece after its read settles and verify the result.

A successful `run_pattern` result may carry `outputConcerns`: `error-branch`
reports an observed failure, `pending` marks an unfinished read, and `no-rows`
marks a settled empty read. Pending counts are placeholders. Reread the same
piece through a minimal unnamed reader, passing its result reference in `inputs`
and exposing pending, error, and counts in `resultSchema`. Repair observed
failures; for a settled empty filtered result, compare the unfiltered count.

An unnamed reader still creates a persisted, detached piece; `assign_slug` adds
it to the registered list. Source-history revisions are storage-retention roots:
unnamed pieces are not transient and are neither deleted nor garbage-collected.
See
[piece execution and retention](../README.md#running-patterns-against-a-fabric-space).

The server binds `127.0.0.1` and asks one thing of a request: that it names this
server's own host. A hostile name that resolves to `127.0.0.1` would otherwise
make these routes same-origin to a browser, and that name is visible on the
wire. Nothing else is asked and no client carries a credential, so the network
is the boundary: run this where reaching it already means being trusted — on a
shared host, a tailnet with an access policy — and not behind a public address.

## Prerequisites

- **Toolshed and shell running locally.** `./scripts/start-local-dev.sh` from
  the repository root, which serves the API on `http://localhost:8000`. See
  [`docs/development/LOCAL_DEV_SERVERS.md`](../../../docs/development/LOCAL_DEV_SERVERS.md).
- **A sandbox runtime.** Every tool the model runs executes in the harness
  sandbox. On macOS that is, unless the environment names another, the native
  runtime: the direct `runsc` driver over the cfc-vm store gVisor's macOS
  installer writes, with no Docker, and the console refuses to start where that
  store is not set up, and on a Mac that is not Apple silicon at all. On Linux
  it is the direct driver too, over the store gVisor's Linux installer writes
  under `~/.local/share/runsc-cfc`, run rootless for a console that is not root,
  with `pasta` (passt) giving its default network egress and the host. The
  console refuses to start where the default network
  (`CF_HARNESS_DOCKER_NETWORK_MODE` unset, or `bridge`) finds no `pasta` or
  `setpriv` on `PATH`, or, for a console run as root, no `unshare` (install
  passt or util-linux; `none` or `host` needs none of the three), and where a
  piece of that store that no setting replaces is missing. A console that is not
  root also needs unprivileged user namespaces, for the store's `runsc`, which
  runs rootless whatever the network, and for pasta's network even where
  `CF_HARNESS_RUNSC_BINARY` names a `runsc`, which runs as it is: where
  `user.max_user_namespaces` is 0, `kernel.unprivileged_userns_clone` is 0 or
  `kernel.apparmor_restrict_unprivileged_userns` is 1, it refuses, naming the
  `sudo sysctl -w` that allows them, or running as root. Every other platform
  has no default, and the console refuses to start there unless
  `CF_HARNESS_SANDBOX_RUNTIME=runsc` names the runtime; see
  [Sandbox runtime](#sandbox-runtime).
- **An identity keyfile.** A PKCS#8 key on this host, the same one the `cf` CLI
  uses. The fabric session loads it to sign with, and the pattern index signs
  its requests with the same identity.
- **A space.** Opening a space never creates one, so the console needs a space
  its identity can write to: the DID of one `cf space create` makes, or the
  legacy name of one that already exists. `assign_slug` composes the URL a
  person opens from the API URL, the space's DID, and the slug.
- **A model provider.** The provider preference lives in
  `$CF_HARNESS_HOME/config.json` and its credentials in
  `$CF_HARNESS_HOME/auth.json`, both written by `cf-harness config set` and
  `cf-harness auth`. `CF_HARNESS_HOME` defaults to `$HOME/.cf-harness`. For
  `openai-compatible-gateway`, the key comes from `CF_HARNESS_API_KEY` or
  `OPENAI_API_KEY` instead. For `openai-codex`, the server starts whether or not
  the credential is connected. It refuses a task while none is, naming
  `cf-harness auth`, and reads the store again for each task, so the task after
  `cf-harness auth login openai-codex` runs without a restart. Its `model.auth`
  health row reports the credential's status as last observed.
- **A model credential.** For `openai-compatible-gateway`, `CF_HARNESS_API_KEY`
  or `OPENAI_API_KEY`; a turn started without one fails on its first model call
  rather than at startup, because the key is read per request.
- **A pattern index URL**, optionally. With one set, the session also offers
  `search_patterns` and `record_feedback`, so a run can find an existing pattern
  rather than write one from scratch, and publishes what it worked out back to
  the index. It is also what the Index view reads; without one that view says so
  and the server answers its route with a 404. Driving a list of tasks through
  this server unattended and counting what they did with the index is
  [the measurement protocol](../docs/pattern-index-measurement.md), whose runner
  reaches this server over the same routes the page does.
- **A public skill registry URL**, optionally. With one set, the parent session
  offers metadata-only `search_skills`; without one, the tool is absent. Its
  registry-reported install counts are unauthenticated and unverifiable, not a
  trust signal, and the tool cannot fetch, read, or load skill content.

## Running it

The console comes along when the fabric does.
`scripts/start-local-dev.sh
--cf-harness` starts one against the fabric it is
starting and stops it with the pair, and loom passes the same flag when it
starts an instance's pair — so on a labs checkout and on a loom host alike,
nobody starts this server by hand:

```sh
./scripts/start-local-dev.sh --cf-harness
```

The flag calls `console:launch`, which is also how to put a console on a fabric
that is already running:

```sh
CF_HARNESS_SANDBOX_RUNTIME=runsc \
  deno task --cwd runtime/cf-harness console:launch --instance <loom-instance>
deno task --cwd runtime/cf-harness console:launch \
  --fabric-api-url http://localhost:8000 --store runtime/toolshed/cache/memory \
  --fabric-identity "$HOME/.cf/my-key.pkcs8" --fabric-space <space-did>
```

The first names the sandbox runtime, `runsc`, with its settings in the
environment as Loom sets them: a launch with `--instance` takes no default, as
[Sandbox runtime](#sandbox-runtime) says.

That task reads the identity, the space and the toolshed URL off a loom
instance's `pieces.json` when `--instance` names one, the store off
`loom toolshed-store-dir`, the connector handles that instance has injected off
its `sqlite-injection/handles.json` receipt. Without an instance the identity
and the space are named — by the flags above, or by `CF_HARNESS_FABRIC_IDENTITY`
and `CF_HARNESS_FABRIC_SPACE`, or by the `cf` CLI's own `CF_IDENTITY` and
`CF_SPACE` — and their absence is an error naming them. The pattern index and
skills registry are this deployment's constants rather than any fabric's. It
prints every value with the record that decided it, and serves on the port
Weaver pairs with. Arguments after `--` reach this server untouched, so every
flag in the tables below is reachable through it. Each of the two refuses a flag
it does not take, naming it and, where one is close, the flag it most likely
meant, and `console:launch` holds the arguments after `--` to the server's flags
before it reads anything, so a misspelled switch stops the launch rather than
going unapplied. A console flag given to the launcher is refused with a pointer
to `--`. A flag given no value is refused too, whether nothing follows it, the
word after it starts with `-`, or its value is empty, rather than falling back
to the default: a value starting with `-` needs the `--name=<value>` spelling.
The server takes no positional argument, and so nothing after a `--` of its own.
`--help` or `-h`, as a word of its own, prints the flags each takes, the
launcher's before `--` and the server's after it, and serves nothing, unless it
is the word after a flag that takes a value, which is that flag given no value.
[`../docs/WEAVER.md`](../docs/WEAVER.md) is the operator procedure it belongs
to, including the tailnet topology and the pre-demo preflight.

Against a toolshed of your own, the environment below is what `console:launch`
would otherwise have resolved:

```sh
export CF_HARNESS_FABRIC_API_URL=http://localhost:8000
export CF_HARNESS_FABRIC_IDENTITY="$HOME/.cf/my-key.pkcs8"
export CF_HARNESS_FABRIC_SPACE=<space-did>
export CF_HARNESS_PATTERN_INDEX_URL=https://index.example/   # optional
export CF_HARNESS_SKILLS_REGISTRY_URL=https://www.skills.sh/  # optional

deno task --cwd runtime/cf-harness console
open http://127.0.0.1:8100
```

`console` and `console:launch` both build the page and then serve it, and differ
only in where the configuration comes from: `console` takes it, `console:launch`
resolves it from the fabric and prints what it found. The page is a
[felt](../../../base/felt/) build: its source is `src/`, its static files are
`public/`, and both are emitted to `dist/`, which the server serves and git
ignores. A server started without that build answers `/` by naming the command
that produces it. While changing the page,
`deno task --cwd runtime/cf-harness
console:watch` rebuilds `src/` on save — it
serves on felt's own port, which holds no API, so keep the console server
running and reload against it after a rebuild. `console:build` is the one-shot
build on its own.

Every environment variable has a flag, and the flag wins:

| Flag                          | Environment                            | Default                                                      |
| ----------------------------- | -------------------------------------- | ------------------------------------------------------------ |
| `--port`                      | `CF_HARNESS_CONSOLE_PORT`              | `8100`; `0` picks a free port, except under `console:launch` |
| `--fabric-api-url`            | `CF_HARNESS_FABRIC_API_URL`            | `http://localhost:8000`                                      |
| `--fabric-identity`           | `CF_HARNESS_FABRIC_IDENTITY`           | required                                                     |
| `--fabric-space`              | `CF_HARNESS_FABRIC_SPACE`              | required, a DID or a legacy name                             |
| `--fabric-foreign-spaces`     | `CF_HARNESS_FABRIC_FOREIGN_SPACES`     | no foreign spaces admitted                                   |
| `--pattern-index-url`         | `CF_HARNESS_PATTERN_INDEX_URL`         | unset                                                        |
| `--skills-registry-url`       | `CF_HARNESS_SKILLS_REGISTRY_URL`       | unset                                                        |
| `--model`                     | `CF_HARNESS_MODEL`                     | the CLI's default model                                      |
| `--reasoning-effort`          | `CF_HARNESS_REASONING_EFFORT`          | the provider's default                                       |
| `--research-reasoning-effort` | `CF_HARNESS_RESEARCH_REASONING_EFFORT` | the provider's default                                       |
| `--workspace`                 | `CF_HARNESS_CONSOLE_WORKSPACE`         | `.cf-harness-console/workspace`                              |
| `--artifact-root`             | `CF_HARNESS_ARTIFACT_ROOT`             | `.cf-harness-console/runs`                                   |
| `--agent-runs-root`           | `CF_HARNESS_CONSOLE_AGENT_RUNS_ROOT`   | `$CF_HARNESS_HOME/agent-runs`; `none`                        |
| `--session-db`                | `CF_HARNESS_CONSOLE_SESSION_DB`        | `.cf-harness-console/sessions.sqlite`                        |
| `--space-db`                  | `CF_HARNESS_SPACE_DB`                  | the space's own database, discovered                         |
| `--max-model-turns`           | `CF_HARNESS_CONSOLE_MAX_MODEL_TURNS`   | the prompt loop's default                                    |
| `--skills-root`               | `CF_HARNESS_CONSOLE_SKILLS_ROOT`       | the repository's `skills/` tree                              |
| `--allow-skill-scripts`       | `CF_HARNESS_ALLOW_SKILL_SCRIPTS=1`     | off; scripts do not run                                      |
| `--allow-browser-host`        | `CF_HARNESS_ALLOW_BROWSER_HOST=1`      | off; a task may declare no host                              |
| `--host-mount`                | —                                      | none; repeatable                                             |

### Skill scripts

Whether a skill this console holds may have its scripts run in the sandbox is
the operator's decision, and the console takes it at launch rather than per
task, since it is about the server rather than about the work:

```sh
./scripts/start-local-dev.sh --cf-harness --allow-skill-scripts
```

Off unless named, and naming it once covers every skill the run holds — a
registry skill and an acquired one alike, because what a script is trusted with
is the sandbox it runs in, which does not vary with where the skill came from.
The value is printed beside the record that decided it, with the rest of what
the launch resolved, so what a console will run is on screen before it binds.

The switch decides whether scripts run and nothing about which bytes. A registry
script is still checked against the run-start registry snapshot, and an acquired
one against the digest taken when it was acquired, so a file changed on the host
after either still refuses.

Publishing to the index is configured the way the CLI configures it, by the same
names:

| Flag                                   | Environment                                       | Default               |
| -------------------------------------- | ------------------------------------------------- | --------------------- |
| `--no-pattern-index-publish`           | `CF_HARNESS_PATTERN_INDEX_PUBLISH=0`              | publishing is on      |
| `--pattern-index-publish-discoverable` | `CF_HARNESS_PATTERN_INDEX_PUBLISH_DISCOVERABLE=1` | recorded, not offered |

A pattern a session authors and runs is recorded against the index unless
publishing is turned off, and is offered to search only when discoverability is
asked for — which is for deliberate corpus seeding, since discoverability is
otherwise earned from later evidence. The
[seeding guidance](../README.md#seeding-the-pattern-index) distinguishes raw
connector readers from pieces built and evaluated with a person.

`--host-mount name=<name>,source=<host path>,target=<sandbox path>[,mode=readonly|writable][,hide=<name>]...`
takes the same spec the CLI takes, and is repeatable. It is how a reference tree
— a corpus to work from, a checkout to read — reaches the sandbox a task runs
in.

### Sandbox runtime

The console selects its sandbox the way the interactive entrypoints do: from its
environment alone, through the derivation every cf-harness entrypoint shares
(`src/sandbox/runtime-selection.ts`), so a console and a batch run started from
one environment execute in the same sandbox. The package's
[CURRENT_STATE](../docs/CURRENT_STATE.md#sandbox-runtimes) describes the driver.

| Environment                      | Selects                                                                                                                                                                                                                                                                                                                                   |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CF_HARNESS_SANDBOX_RUNTIME`     | `runsc`; `docker`, the Docker driver cf-harness no longer has, and any other value refuse to start. Unset, or set to white space alone, macOS takes the native runtime from the cfc-vm store and Linux from the store under `~/.local/share/runsc-cfc`; every other platform, and a launch with `--instance`, refuses                     |
| `CF_HARNESS_SANDBOX_ROOTFS`      | under `runsc`, the rootfs a bundle names; unset on macOS, `images/kitchensink` in the store `CFC_VM_HOME` names, else in the one under the home, and unset on Linux, `images/kitchensink` in `~/.local/share/runsc-cfc`, whether `runsc` is named or the default                                                                          |
| `CF_HARNESS_RUNSC_BINARY`        | under `runsc`, the `runsc` binary; unset, a named `runsc` is looked for on `PATH`, and the macOS or Linux default takes its store's `bin/runsc` (on Linux, `~/.local/share/runsc-cfc/bin/runsc`). On Linux, a named one is run as it is, without `--rootless`                                                                             |
| `CF_HARNESS_RUNSC_CFC_POLICY`    | under `runsc`, the CFC policy; unset, `$HOME/.local/share/runsc-cfc/cfc-policy.json` if there, which is the Linux store's own, and under the macOS default the store's `policy.json` next                                                                                                                                                 |
| `CF_HARNESS_DOCKER_NETWORK_MODE` | the network mode, in the vocabulary of the Docker driver it kept the name of                                                                                                                                                                                                                                                              |
| `CFC_VM_HOME`                    | the cfc-vm store the macOS `runsc` and the macOS default use; unset, `~/Library/Application Support/cfc-vm`                                                                                                                                                                                                                               |
| `CFC_VM_FORWARD_PORTS`           | the host ports a sandbox reaches, comma-separated: the macOS `runsc` forwards them into its VM, and on Linux pasta forwards them and no other port of the host's loopback, whether `runsc` is named or the default; unset, the Linux default's sandbox reaches every port of the host's loopback, and a named `runsc` under `bridge` none |

A console launched for a Loom instance takes no default at all. `console:launch`
given `--instance`, which is how `scripts/start-local-dev.sh` launches it where
`LOOM_INSTANCE_ID` is set, refuses to start on any platform where the
environment names no runtime, saying that Loom must name `runsc`: Loom chooses
each instance's runtime, and a console on a default could be on another than the
instance's runs. It tells the console it serves to hold to the same. What
follows is the default of a launch with no `--instance`.

A session stays on the runtime it started on. A follow-up turn on a session a
console with the Docker driver started is refused as `provider-mismatch`, saying
that driver is gone: start a new session. The
[cf-harness README](../README.md#sandbox-runtimes) sets out how runs and
sessions are bound.

With no runtime named on macOS, the console and `console:launch` refuse to start
unless the store holds a `config.json` and each piece no setting replaces: an
executable `bin/runsc` and `bin/cfc-vm` unless `CF_HARNESS_RUNSC_BINARY` names a
binary, the `images/kitchensink` directory and the `ext4/kitchensink.ext4` image
unless `CF_HARNESS_SANDBOX_ROOTFS` names a rootfs, and its own `policy.json`
unless a CFC policy is under the home or `CF_HARNESS_RUNSC_CFC_POLICY` names
one. The binaries, `config.json`, the rootfs directory and the image have to be
the files and directories themselves, not symbolic links. The refusal names the
store and what is missing. They refuse the same way where a default CFC policy
could not be read, and where the store is reached through a symbolic link, which
the macOS `runsc` cannot run from. The Docker driver's own variables,
`CF_HARNESS_RUNSC_CFC_RESULT_DIR` and
`CF_HARNESS_RUNSC_CFC_INVOCATION_CONTEXT_DIR` among them, are read by nothing,
so a stale environment that sets them serves as if it did not. The package's
[current-state reference](../docs/CURRENT_STATE.md#selection) has the rule in
full.

The batch CLI's `--sandbox-runtime`, `--sandbox-rootfs` and
`--sandbox-cfc-policy` are refused here and by `console:launch`, in any
spelling, naming the variable to set instead: the launcher reads the same
environment to decide what it prints, and a flag one of them read and the other
did not would leave the launch and the console describing two different
sandboxes.

The console builds the direct driver: no Docker, and the runtime description
reads `runsc-cfc`. `bash` takes no `session`: the console's turns run at
`enforce-strict`, and no enforcing run can use a sandbox session, and on Linux
pasta's default network offers none either. `console:launch` refuses
`--cfc-result-dir` and `--cfc-invocation-context-dir`, the Docker driver's
sidecar directories, as flags it does not take. It prints the `runsc` binary,
rootfs and CFC policy, and so does the server when it binds. With no CFC policy,
which only a named `runsc` can have, both say that every turn is refused.

Both printouts say how the driver was selected. `console:launch` prints a
`sandbox` row whose source is `CF_HARNESS_SANDBOX_RUNTIME`, inherited, or the
harness default with its platform and, on macOS and Linux, the native store (on
Linux `~/.local/share/runsc-cfc`); and beside each of the `runsc` binary, rootfs
and CFC policy, the variable that named it, the native store, or the harness
default. The server's banner opens its sandbox lines with the driver followed by
`named by CF_HARNESS_SANDBOX_RUNTIME` or `default on <platform>` and the reason.

Every turn scans the skills root and records the registry on its run before the
first model call, so `read_skill_resource` can answer and a delegated
`pattern-author` child inherits its profile's preloaded skills — the authoring,
schema, and UI guides. A turn whose run carries no registry authors patterns
without them. Tools read the tree on the host, so it needs no sandbox mount; the
registry names host paths, and the run's `skill-registry.json` artifact records
what the scan found.

Everything the server writes lives under `.cf-harness-console/` in the working
directory — the sandbox workspace, run artifacts, and the session database.
`CF_HARNESS_CONSOLE_DIR` moves the whole tree. Give each console a directory of
its own: nothing stops two from sharing one, and two that do interleave their
runs, so a run record names a session the other console holds. `console:launch`
names one per fabric and port for that reason.

`--session-db none` keeps sessions in memory for the life of the process, which
is what a throwaway run wants. Otherwise sessions, turns, and events are
durable: restarting the server and reopening the page replays the log.

## HTTP routes

Every route is behind the loopback `Host` check. A caller that names this
server's host may call any of them, in one request, with no preceding one,
except the two `/api/browser-host/` routes, which also take the per-turn token
`POST /api/task` answered with when the task declared a browser host.

| Method | Route                        | Result                                                                                  |
| ------ | ---------------------------- | --------------------------------------------------------------------------------------- |
| `GET`  | `/api/health`                | Console health, configured Fabric API URL, and honestly limited Fabric-session liveness |
| `GET`  | `/api/health/detail`         | Cached operator observations with deciding records, times, causes, and remedies         |
| `POST` | `/api/task`                  | Starts a session or a follow-up turn                                                    |
| `POST` | `/api/cancel`                | Cancels the active turn, recording the reason the caller gives                          |
| `POST` | `/api/browser-host/stream`   | A turn's browser operations, over SSE, for the holder of its host token                 |
| `POST` | `/api/browser-host/result`   | The host's result for one operation                                                     |
| `POST` | `/api/client-actions`        | Settles one action the model asked the person's client to perform                       |
| `GET`  | `/api/sessions`              | Durable session summaries                                                               |
| `GET`  | `/api/status`                | Session status and artifact roots                                                       |
| `GET`  | `/api/policy`                | What a new session here would run under                                                 |
| `GET`  | `/api/turns/<turnId>/result` | Durable structured result for a completed turn                                          |
| `GET`  | `/api/events`                | Live and replayed chat events over SSE                                                  |
| `GET`  | `/api/runs`                  | Run summaries                                                                           |
| `GET`  | `/api/runs/<runId>/...`      | Run detail, flow, artifacts, and tool outputs                                           |
| `POST` | `/api/index/call`            | One allowlisted pattern-index read                                                      |
| `POST` | `/api/index/feedback`        | Records one up or down vote on a pattern in the index                                   |
| `POST` | `/api/index/retract`         | Retracts an owned generation in favor of its direct successor                           |
| `GET`  | `/live/<sessionId>`          | The live pane for one session; takes `?turn=<turnId>` and `?piecesBase=<url-prefix>`    |

Health returns `ok`, `fabricApiUrl`, and `fabricSession`. The last field is
`unverified`: the console has no inspectable Fabric-session connection state,
and HTTP reachability, configuration, or factory existence says nothing about
whether a retained session can complete an operation. The field does not spend a
provider turn or make a Fabric round trip. A caller needing proven substrate
liveness must perform a separate probe.

`GET /api/health/detail` returns `{version: 1, generatedAt, rows}` for an
operator status panel. Each flat row carries `id`, `group`, `label`, `state`,
`value`, `source`, and `checkedAt`. `source` is always a short human label;
optional `detail` is one opaque string retaining the exact deciding paths,
command, or endpoint for a selectable disclosure. URL credentials, query values,
fragments, and connector references are omitted. Fixed labels use Title Case;
connection names retain their recorded spelling. `reason`, when present,
explains the cause; `remedy` names the operator action that can change it.
Groups are open strings so clients can render new checks without learning new
fields. `generatedAt` timestamps the snapshot; `checkedAt` timestamps each
deciding observation. States are `ok`, `degraded`, `failed`, or `unknown`. Only
an unknown row can have a null timestamp. An unavailable observation stays
unknown rather than claiming a failure.

Configuration rows name the active console address, port, space, store, model,
sandbox runtime, and skill-script switch. The sandbox runtime's row carries, as
its detail, the variable that named the runtime or the platform default that
selected it. The launcher passes its decision report directly into the server:
connector rows retain every accepted or refused grant, its CFC classes or
refusal reason, and the injection receipt and piece declaration that decided it.
Changing those files requires a console restart to establish new grants. A
server flag takes precedence over the inherited launch value and its source. A
directly configured server reports its explicit grants and marks the full
connector inventory unknown. An absent injection receipt is also unknown; an
observed empty receipt establishes an empty inventory.

External rows check the selected sandbox driver and the configured index's
health and enrollment for the console identity. The **Sandbox Runtime** row,
`sandbox.runtime`, ends its detail with how the driver was selected, as
`selected: runsc (default on macOS: the native store at <store>)` reads for the
native runtime. The sandbox rows resolve the driver's configuration the way a
turn resolves it, and report whether the `runsc` binary is an executable file,
whether the rootfs is a directory, and whether a CFC policy is configured,
readable and a JSON object. A policy that is missing, not a file, unreadable for
want of permission or malformed is failed: runsc cannot use it, and every
command's output then arrives without a CFC result and is denied to the model.
The console takes no enforcement mode, so its turns run at `enforce-strict`, and
with no policy the runtime row is failed because the engine refuses every turn
before any tool runs.

On macOS the direct driver runs every sandbox in one VM, which `runsc` starts on
a command's first use and which stops itself once it has gone its idle timeout
without a client: `idleTimeoutSec` in the store's `config.json`, 600 seconds
unless set. The rootfs there is only a marker directory, empty by design, so the
rows above can all read ok while that VM is dead. The **Sandbox VM** row,
`sandbox.vm`, reads the VM itself. It looks in the store `runsc` uses —
`CFC_VM_HOME`, or else `~/Library/Application Support/cfc-vm` — and is there
only on macOS and only where that store holds a `config.json`. Each line of the
table applies where no line above it does:

| What it finds                                                                                                                       | State and value                         |
| ----------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------- |
| a `config.json` that cannot be read as a JSON object, in which case the daemon is not looked for                                    | unknown, `not verified`                 |
| no `daemon.sock`, or one nothing listens on                                                                                         | ok, `idle; starts on first use`         |
| a `daemon.sock` that cannot be looked at, or that cannot be connected to for any reason but nothing listening on it                 | unknown, `not verified`                 |
| no answer within fifteen seconds, a hang-up with nothing said, or an answer that is not a status                                    | failed, `the VM daemon does not answer` |
| a status without the guest's figures                                                                                                | failed, `the VM guest does not answer`  |
| a status, where the store's path cannot be resolved to tell which of its images the rootfs names                                    | unknown, `not verified`                 |
| a status, where the rootfs names no image of the store, or one the VM attached, or one whose `ext4/<key>.ext4` file the store holds | ok, `running`                           |
| a status without the image the rootfs names, and an `ext4/<key>.ext4` that cannot be looked at                                      | unknown, `not verified`                 |
| a status without the image the rootfs names, and no `ext4/<key>.ext4` file                                                          | failed, `the VM has no <key> image`     |

The question is the one line `#cfcvm status` on the daemon's socket, and the
running row's `detail` carries the answer's uptime, the guest's memory and the
images the VM attached. The daemon answers it after asking its guest, which it
gives up on after ten seconds, so the row waits fifteen for the answer. The
daemon counts the question as client activity, which restarts its idle timer,
and it takes the idle timeout from the same `config.json`. So the row asks
nothing where there is no socket or that file cannot be read, and holds any
answer a daemon gave, a status or anything else, for its idle timeout and 30
seconds before asking that daemon again. It asks at once where it holds no
answer: where the socket is not the one the last answer came on, or where the
last question got none, whether none came within the bound, the exchange failed,
the daemon hung up with nothing said, or the socket could not be connected to.
While it holds an answer, it connects and hangs up without a word, which the
daemon closes without counting as activity, and reports that answer, with the
time it was given, against the store as it is: installing a missing image's
block file clears that row at the next refresh without a question. A connection
that finds nothing listening reads idle, and one that fails otherwise reads
unknown; either drops the answer held. A daemon that has stopped, whether it
removed its socket or not, therefore reads idle at the next refresh. Watching
the row never starts a VM, and does not on its own keep one up: a VM nothing
else uses stops before the next question, which finds no daemon. The most it
does is keep a VM up for one idle timeout after its last use. Another client
asking in between, a second console's row among them, counts as use.

Each probe caches independently for 30 seconds. Reading the route returns the
current snapshot immediately and schedules stale checks in the background,
sharing any in-flight check. No probe is awaited by the route. The timestamp
remains visible while an observation is being refreshed. Model rows describe the
startup provider and credential source without exposing credentials or making a
model request; a configured API key does not prove provider acceptance. An
executable `runsc` does not prove a sandbox can execute a task, nor does a
rootfs directory, a running VM holding its image, or a policy that parses:
nothing here starts a sandbox, and only `runsc` knows a policy's schema.
Fabric-session liveness remains unverified, and Loom, toolshed, and application
pin status belong to the application that observes them directly.

A task body carries the text, optionally the session to continue, and optionally
the cells the task is to be computed over, published patterns, and the
originating durable Loom. Optional `loomId` is captured per turn, persisted, and
returned as `originLoomId`; it never changes with later UI focus:

```json
{
  "text": "summarize this trip",
  "sessionId": "…",
  "inputCells": [
    { "name": "itinerary", "ref": "/of:fid1:…/days" }
  ],
  "patternRefs": [
    { "patternId": "…" }
  ]
}
```

An input cell is named per task rather than per session, because a turn is its
own run with its own handle table: the tokens the model is given are the ones
that turn's run minted. What the model receives is a token and the caller's own
name for it — never the reference, and never what the cell holds. The reference
grammar is `--input-cell`'s, so a spelling the CLI refuses is refused here with
a 400 before any turn starts: a `ref` has to be a link naming an entity
(`/of:fid1:…/path`, or `computed:`), not a bare hash. A cell that passes the
grammar and still cannot be minted — one in an unadmitted foreign space, say —
fails the turn rather than starting it without what the caller attached, and
that turn is terminal like any other failed one.

The operator can admit foreign references at startup with
`--fabric-foreign-spaces '{"did:key:zForeign":"https://foreign.example/"}'`. The
value maps explicit space DIDs to HTTP(S) origins. It registers the routes for
the session and governs attachment minting, `describe_handle`, and `run_pattern`
together. `{}` clears an environment default. A task body and a model tool call
cannot change this setting. Reads use the session identity's existing rights and
retain the source CFC labels; handles do not declassify. See
[foreign reference admission](../README.md#running-patterns-against-a-fabric-space).

A `ref` may also name a piece the way a person sees it named, which is what a
caller showing a rendered piece has to work with:

```json
{
  "text": "make the headings readable",
  "inputCells": [
    { "name": "pattern_1", "ref": "pattern:<space-did>/reading-list" }
  ]
}
```

`pattern:<space>/<slug>`, or the bare `<slug>` meaning a piece in this console's
own space. `<space>` is the space's DID, or the legacy name a console was
configured with. The session resolves the name to the piece's address before it
mints a handle, so what the handle table holds is the address either way and the
model is told no more than it is told for any other cell. The alternative is
every surface holding a piece deriving fabric ids of its own, which is one copy
of the runtime's addressing rules per client — and a client is exactly where
that copy goes stale.

Which side answers which mistake follows from what each side can know. A slug
the runtime's own rule refuses, an address carrying a path under the piece
rather than the piece, an address naming a space that is not this console's, and
a reference into a foreign space the operator did not admit are decidable from
the text, so the route answers **400** naming which — the caller cannot see the
space this console runs against, so a mismatch is this side's to explain. The
route holds each reference to the rule the session's mint holds it to: the
console resolves a configured legacy name to its DID at startup, as the session
does, so an address may name this console's space by either. Whether the space
HOLDS that slug is not a fact about the text; the turn finds it out and fails
naming the slug, under the rule above that governs every reference which parses
and still cannot mint.

The address is scoped to pieces. A pane may show any cell in a space, and the
general case is CT-2319's; a slug names a piece or it names nothing, which is
what lets this resolve with no vocabulary the space does not already have. The
retired `piece:` spelling is not read as an address — one name for one thing.

A pattern reference names a published pattern by the index's own id, which is
the content-addressed identity of its source: it names an entry the index holds
or it names nothing, and the id is the whole of the reference. The turn's run
resolves each one against the index before its first model turn and seeds what
comes back as a `search_patterns` hit, so the model runs it with `run_pattern`'s
`patternId`, composes it through its `cf:pattern:` specifier, or selects it for
a child with `delegate_task`'s `patternRefs`, without searching for it. What the
reference grants is what a search hit grants — compose this source by identifier
— and attaching one asserts nothing about whether the pattern works.

The grammar is the run's, so a value that is not an id is refused with a 400
before any turn starts, as a bad `ref` is; so are more than eight references and
the same id twice. Whether the index holds an id is the run's to find out: an id
it does not hold fails the turn, naming the id, rather than starting it without
what the caller attached. A task attaching patterns needs a console started with
a pattern index (`--pattern-index-url`).

The completed-turn result is:

```json
{
  "outcome": "completed",
  "sessionId": "…",
  "continuable": true,
  "looms": [],
  "pieces": [
    {
      "slug": "reading-list",
      "url": "http://localhost:8000/<space-did>/reading-list",
      "space": "<space-did>"
    }
  ],
  "spaceName": "<space-did>",
  "finalText": "Your reading list is ready."
}
```

`outcome` is `completed`, `question`, or `gave-up`. All three are normally ended
turns and return **200**. A question includes `question: { "text": "…" }`; a
give-up includes `reason: "…"`. A completion the model ended with `finish_task`
includes `answer: "…"` and, when it named any, `actions`: the client actions the
host performs in order, each an `open_loom` with a `loomId`, a `command` with a
slash-command `line`, or an `open_url` with an http or https `url` (the
[harness README](../README.md) gives their shapes). Each field is present only
for its matching outcome. `finalText` carries the human-readable answer,
question, or reason in every case. An older result without `outcome` means
`completed`. When reading stored artifacts, an unfamiliar nonempty outcome word
also means `completed`, so a pin change or rollback does not hide a finished
turn's result. Its `finalText` remains available. Malformed objects remain
invalid; new tool calls and writes use the closed three-outcome contract.

Optional `usage` contains the run report's cumulative `inputTokens`,
`outputTokens`, and other reported token/cache/cost fields, including research
and child calls. Reports without `totalUsage` use their legacy `usage` field.
Unreported fields remain absent; they are not zero. `costUsd` is provider
reported and `estimatedCostUsd` is the harness estimate, with neither presented
as a total when any call lacks the corresponding cost. Optional `elapsedMs`
measures wall time from the durable turn start to its terminal event; it is
omitted when the turn timestamps are unavailable or invalid.

`sessionId` identifies the conversation on every result. `continuable` says
whether it currently accepts another turn: the session must be idle and
reusable. A reply uses the existing task route with that `sessionId`, so the
question and its tool context remain in the conversation after a restart too.
Clients retain the piece-to-session association for questions and give-ups as
well as completed tasks. A closed or busy session reports `continuable: false`;
this preflight value can change before the next request arrives.

`pieces` is always present, including as `[]` when the run assigned no slug.
`looms` is also always present: it contains verified current-turn composition
receipts, replay flags, and current versions, and is empty when the run composed
none. Optional `originLoomId` is the turn's submitted origin. Enable the tools
with `--loom-authoring-config` or `CF_HARNESS_LOOM_AUTHORING_CONFIG`; the
complete contract is [Durable Loom authoring](../docs/LOOM_AUTHORING.md). Each
entry copies `slug`, `url`, and the piece's space DID `space` from the output a
successful `assign_slug` call persisted; the model is shown the slug alone. A
successful call whose output does not read back makes the result unavailable
rather than leave the piece out. When that same held token also appeared in a
verified successful composition, optional
`loomComponents: [{loomId, componentId}]` identifies its saved membership. The
correlation uses unique matching current-turn tool calls and request-order
receipt IDs, never the human slug or assistant prose. When using this metadata,
clients suppress duplicate placement only after verifying the pair in a freshly
opened manifest. Weaver also retains a legacy exact-reference membership check;
absent either proof it keeps ordinary placement. Different tokens for the same
Pattern are not inferred equivalent. No cell address or token is added to the
result. `spaceName` is this console's space as it was configured: its DID, or
the legacy name it was started with.

The route never holds a request open; it answers with where the turn stands, and
the status code says whether asking again can change the answer:

| Turn                    | Status | Body                                            |
| ----------------------- | ------ | ----------------------------------------------- |
| running, or canceling   | 409    | `{ code: "turn_not_completed" }` — ask again    |
| completed               | 200    | the result above                                |
| completed, no artifacts | 404    | `{ code: "turn_result_unavailable" }`           |
| failed                  | 410    | `{ code: "turn_failed", detail: <chat error> }` |
| canceled                | 410    | `{ code: "turn_canceled", detail: <reason> }`   |
| unknown                 | 404    | `{ code: "turn_not_found" }`                    |

Every body carries an `error` string beside `code`. A poller's whole rule is:
409 keep polling, 200 read the result, anything else stop. 410 is what a turn
that died before its first model turn answers too — a turn is terminal after
every way it can fail, not only after the model has been asked.

The same holds for the run behind the turn. Its `run-state.json` under the
artifact root reads `status: "running"` from the moment the turn takes it,
through every tool call, until the turn ends; `completed`, `failed`, or
`canceled`, with `endedAt` and `terminalReason`, appear once and only when it is
over. A `failed` run carries the failure under `failureRecords` and
`primaryFailure`, and `terminalReason: "setup_error"` names the run that never
reached a model turn. The run's controlling abort signal records
`status: "canceled"`, `terminalReason: "canceled"`, and `cancelReason` in both
state and report. Cancellation adds no failure record. Active delegated children
unwind with the same outcome; children that already completed keep their
outcome. A tool output returned during cancellation remains in the artifacts and
is linked from the canceled tool activity. An unrelated provider `AbortError` is
a failure unless the run's own signal was aborted. Resuming a run clears its
prior terminal status and cancellation reason.

## What you'll see

Type a task — "build me a page that tracks the books I'm reading" — and press
Start. The feed then shows, in the order the harness produces them:

- **`calling <tool>`** as each tool call begins, with its input summary.
- **`<tool> completed` / `failed`** with the result the model read, truncated.
- **the model's reasoning**, as the provider summarizes it, before the calls and
  the text it led to, where the provider gives a summary.
- **assistant text** between tool calls.
- **a nested subagent block** under each `delegate_task` entry, headed by the
  child's profile and the goal it was given, holding the child's own tool and
  assistant lines as they happen and closing with the child's status.
- **the final text** of the turn, in a boxed entry, when it completes.

The `turn_completed` event carries the same `outcome` and its matching answer,
actions, question, or reason at the event level, and the structured object under
`result`. Its turn attribution is unchanged. Live streams and replayed durable
events have the same shape, so a caller can open `result.pieces[0].url` or
perform `result.actions` without parsing assistant prose. Pollers read the same
object from `GET /api/turns/<turnId>/result`.

A completed Fabric task either produces a named UI piece or ends with a
`finish_task` answer. Something built or shown is named through `assign_slug`; a
data-only computation is not the user-facing result. Revising an existing piece
can confirm its existing slug. An answer in words is the `finish_task` message,
with no pattern built to hold it. A plain-text completion without a successful
naming receipt is returned to the model for correction within its current turn
budget.

During the turn, `turn_usage` events carry `{ turnId, usage?, elapsedMs? }`
after each completed parent, private research, or child model call. `usage` is
the cumulative root-turn total, so clients replace their displayed total rather
than adding events together. A child's calls count while it is running and
remain counted if it fails; the child's return adds no second charge. The
envelope and event both identify the root turn. Updates use the ordinary durable
event stream and replay in sequence. Counts do not include tokens still being
generated in a provider request. The next turn starts its own total, and updates
stop when a turn is canceled. An older console without `turn_usage` still
exposes its existing terminal usage when available.

The parent calls `finish_task` alone to give its answer, ask a question, or
explain why it cannot proceed. This uses the ordinary tool policy and artifact
path, then ends the turn without another model request. The live pane shows the
sentence as "done", "waiting for your answer", or "stopped", without a failure
badge. Child agents report blockers to their parent; they cannot end the user's
task themselves.

When a turn that named a piece completes, the page raises an **Open your piece**
link above the feed, with the URL the `assign_slug` call persisted under
`<artifact-root>/<run-id>/tool-outputs/`. That link is the point of the surface:
everything above it is the work, and the link is what the work produced. The
Runs view below reads the same output back.

Cancel stops the running turn. The session survives a cancel and a page reload
both — the stream resumes from the last event the page rendered rather than
replaying the feed.

## Browser hosts

A task body may carry `browserHost`, an object declaring that the caller can
host the turn's browser — show a web page to the owner and execute the `browser`
tool's operations in it:

```json
{
  "text": "find the book on my list",
  "browserHost": {}
}
```

The declaration is an object so it can grow; the console reads nothing in it
yet, and leaves alone a field it does not know. The answer carries a
`browserHostToken` beside `sessionId` and `turnId`, given to the task's starter
and nobody else.

A task may declare a host only on a console its operator launched with
`--allow-browser-host`, or with `CF_HARNESS_ALLOW_BROWSER_HOST=1` in its
environment; the local dev script passes the flag through when named:

```sh
./scripts/start-local-dev.sh --cf-harness --allow-browser-host
```

A console launched with neither answers the declaration 403. Only a console
launched with one of them lists `browser_host` among the
[client protocol](#client-protocol) features it serves, so a host reads
`GET /api/status` to learn whether to declare itself. A turn with a host runs
under its session's policy with browser children added to drive the host, and
the session's other turns run under its policy as it is. The token binds the
stream and the results to the caller that declared the host, and vouches for
nothing else about it.

The holder of the token attaches with `POST /api/browser-host/stream`,
`{"turnId", "token"}`, answered with Server-Sent Events: each operation arrives
as a `request` event whose data is `{"id", "session", "operation"}`, with
`session` absent for the turn's unnamed session, and a `close` event says the
turn is over and the stream ends. Operations sent before the host attaches wait
for it, and the first attach is the only one: a second answers 409. Each result
goes back with `POST /api/browser-host/result`,
`{"turnId", "token", "id", "result"}`; a result that is not one answers 400, an
id nobody waits on 404, and a body over 32 MiB 413 without the rest being read.
A request whose token does not match answers 404, as one for a turn with no host
does. The token rides in the body so it appears in no URL and no log line
between the host and the console.

An operation waits for its result however long it takes, since a hand-off waits
for the owner. The run can end it early by aborting it. One the host has not
been sent is simply withdrawn; one it holds is withdrawn with a `withdraw` event
whose data is `{"id"}`, and the host stops it if it can and answers it as it
ended. That answer is the acknowledgment: no later operation for the same
session reaches the host until it arrives, so nothing the host does for a
withdrawn call overlaps the next one in its session, while other sessions carry
on. A `session-list` or `site-of` concerns no one session, and waits on none. A
request with a malformed session name, a `session-open` or `session-close` that
names no session, a `session-list` or `site-of` that names one, and a `site-of`
asking about more than 1000 hosts are answered `invalid` without reaching the
host. A result that is not one for its operation settles the operation as failed
rather than leaving it waiting. When the host's stream ends, every outstanding
and later operation settles as `session-ended`, and so does every operation when
the turn ends. The operation and result shapes are
`src/contracts/browser-host.ts`.

The `/api/` routes answer only the console's own page and clients that are not
browsers: a request a browser marks as a navigation, or as made by another
site's page (`Sec-Fetch-Mode: navigate`, or a `Sec-Fetch-Site` other than
`same-origin` or `none`), answers 403, so a page an agent opened can neither
load a route nor reach one from elsewhere.

## The live pane

`GET /live/<sessionId>` is the same work in a column, for a host that can show a
task running beside the thing that asked for it and can only open a plain web
address. It is served from the same build as the console page, and the `Host`
gate covers it; the content security policy that keeps the console page out of a
frame keeps this one out too. It is opened at the top level of a view, never
framed.

`?turn=<turnId>` narrows the pane to one turn. Without it the pane shows the
session's activity in order, however many turns it has taken.

`GET /live/<sessionId>/` — the trailing-slash form — answers `308` to
`../<sessionId>`, query and all. The pane's stylesheet and script are written
relative to `/live/<sessionId>` (see below), so the slashed form would resolve
them one level too deep; the `Location` is relative so it lands under whatever
prefix a host fronts the console at, with no rewriting on the host's side.

Both pages address the console RELATIVE to where they were opened — assets,
`/api` fetches and the event stream all go under the mount `src/mount.ts` reads
off the page's own address — so a host may serve the console under a prefix on
its own origin (loom's daemon fronts it at `/harness-console`, rewriting `Host`
to the loopback address this server insists on). At the console's own root the
mount is empty and every path is what it always was.

`?piecesBase=<url-prefix>` says where the host renders a piece. A piece's own
address is the one `assign_slug` recorded, which is the Fabric API's; a host
that shows pieces somewhere else — a pane of its own, say, where the API's
address answers with a login gate instead of the piece — names its prefix here,
and every piece link on the page is composed as `<piecesBase>/<space>/<slug>`
from the space DID and slug the run recorded, written as the shell writes a
piece's path. With no prefix named, or no space recorded, the recorded URL is
used as it stands rather than rebuilt. The prefix has to be an absolute `http`
or `https` URL: it arrives from whatever opened the page and ends up in an
`href`, so anything else — a `javascript:` URL, a relative path — is refused,
the page says so, and the links stay on the recorded address. The console
composes against a prefix it is given and knows nothing about the host that gave
it.

The pane reads the same event stream the console page reads, from sequence zero
— so a pane opened halfway through a turn shows the steps that already happened
rather than only the ones that follow, and a reconnect resumes from the last
event it rendered. What the stream carries is the order and the outcome; what a
call was given, what CFC decided about it, and what it withheld from the model
come from the turn's own run, which the pane re-reads when one of its tool calls
completes. The run id of a console turn is the turn id, so no route composes
that address and no lookup stands between the two.

Before the calls a model makes, and before what it says, the pane shows what it
was thinking, as the provider's summary of its reasoning sums it up, set in
italics under the parent or the subagent it came from; the console page shows
the same summary above the step it led to. A model that reasoned little may have
no summary, and a gateway model has one only when the run names a reasoning
effort, since the gateway also serves models that do not reason.

Each step is one row. The row starts with a dot that says whether the step is
running, finished, or failed. Then it says what the step did. At its end, it
shows how long the step took and a shield for what CFC decided. Those sit level
with the row's first line, however many lines the row wraps onto. The shield has
no word beside it when CFC let the step through, held nothing back, and raised
nothing. Otherwise, the word says what happened: "blocked" when CFC refused the
step, "withheld" when part of the result was held back from the model, "warning"
when CFC raised a warning, and the decision itself for anything else.

A row CFC recorded anything about opens to say why, in words an owner can read.
The explanation starts with the verdict. Then it gives a sentence for each
reason CFC gave, such as "This work traces back to a request you made yourself.
Agents act only on your own requests, never on instructions they read along the
way." A reason about the run's task, like that one, opens with what the check
read: the prompt slot the run's task was bound under, which records how the task
was given and where it was entered. Any other reason, such as a tool the run may
not use, has a sentence of its own. A task bound as the owner's direct command,
as every task entered at the console is, traces back to a request the owner made
"in the console" or "on the command line". A task given as background
(`context`) or as a quotation (`quote`) is described as that, not as a request
from the owner. A run that bound no prompt slot is described as having nothing
that records who asked for its work. A helper agent's work traces back through
the run that started it. The kind of effect the step has, and the reason codes
themselves, are on hover, for an engineer who needs them. When part of a result
was held back from the model, the row also opens to show what was held back.

What a step did is the tool's name, followed by what the call was about: the
numbered `run_pattern` attempt and the compiler's word on it, the slug
`assign_slug` registered, the query a search was given, the question legacy
`query_docs` asked, or the Common Fabric task `research` investigated. A
`browser` call says what it did in a sentence of its own instead. A call that
started a subagent is shown as the subagent's row, which names the agent and the
task it was given.

A completed turn ends the pane with its answer, the final text rendered as
Markdown in place of the block it streamed as, and the piece link the turn
produced, if it produced one, which is what the pane is watched for. A turn
`finish_task` answered keeps the block it streamed, since the answer came from
the tool rather than from that block, and closes with the answer. Raw HTML in
the answer is not rendered, and a link is kept only when it points at a web
address, with the host it goes to shown beside it. The turn's result carries the
final text as written and, as `revealed`, the string each `cfh:v:` return
referent it names stands for; the pane shows each such string in place of its
token, in the answer and in a question or a reason for giving up, marked as
something an agent found, so the owner sees a value the parent held only as a
name. A string is only ever text there, and never part of a link: a link the
parent wrote to a token keeps the token as its destination, and is dropped as
not a web address, and a token in a link's label stays a token, so a found
address never labels a link that goes somewhere else. The answer shows such a
string only when its label fits the console's display ceiling, which
`display-ceiling.ts` defines. A token whose value does not fit stays a token.

A `browser` call's row says what it did, and to what, in words, such as
`Open https://example.com/`, `Go back`, `Click at 120, 340 on the screenshot`,
`Type "cat food" into “Search” field`, or `Press Enter`. Anything the agent
wrote out, such as an address or a value it typed, reads as plain words, even
when it looks like a handle. Anything the agent only named is set apart in a
box. The box shows what the name stands for, as far as the view knows, and its
hover says what the agent held in its place.

A page element is shown the way the last snapshot before the call described it.
Its name is the page's own text, so the view puts it in quotation marks that the
view draws itself, and its hover names the site the text came from. The
element's role follows in words, such as "field" or "link". When no snapshot the
view can read describes the element, the box says "an element of the page".

A handle is set apart the same way wherever it appears: in a `browser` call's
value, in any other tool's line, in a subagent's task, or in a step's progress
text. An agent that holds a handle holds only a name for something, not the
thing. A return referent (`cfh:v:`) is a value another agent found. The box
shows that value when the run says its label fits the console's display ceiling,
with its control and direction characters written as escapes, and names beside
it the sites the value came from. When the run says the label does not fit, the
box shows a lock and the words "a value hidden from this view". Until the view
knows either way, the box says "a value another agent found". An address handle
(`cfh:a:`) names an item stored in the space. The box shows the item's name when
the run gave it one, and "a stored item" otherwise. `/api/runs/<runId>` returns
the values the console may show as `revealed`, the sites each came from as
`sites`, and the tokens of the rest as `hidden`. The run state it returns holds
no return referents, so a value reaches the page only through `revealed`.

The console's display ceiling, which `display-ceiling.ts` defines, is the one a
display has when no authored policy covers it (CFC §8.10.6), the same one the
shell gives its own display. Its audience is the console's owner: the identity
the console's fabric session signs as. It admits a label naming that owner, and
the whole family of prompt caveats, which is what a web page's content carries.
A prompt caveat says not to trust content as instructions to a model. A display
shows the content to a person, so admitting the caveat does not discharge it. A
clause of alternatives fits when one of its alternatives fits (CFC §8.10.3), so
the owner's own prompt, the hits released from their data, and their account
data on a site, as a browsing run labels each, `anyOf(User(owner), ...)`, are
shown. A clause none of whose alternatives fits, such as one naming only someone
else, a space, a web origin, or another kind of caveat, does not fit, and
neither does a label that could not be read, even as one alternative among
others. A console that cannot read its owner's identity shows only values whose
label names no one.

## Sessions

The session a page is showing is named in its address, as `?sessionId=<id>`. A
started task puts it there, so the address bar always holds a link back to the
run: open it later, or on another tab, and the page replays that session's whole
event log from the start and draws the same feed the live run drew, nested
subagent blocks and piece link included.

With no session named, the page lists the sessions this server knows — the most
recently touched first, each named by the task it was given — and following one
opens it.

An open session takes another turn: the box sends a follow-up into the session
being shown rather than starting a new one, and the feed continues rather than
clearing. A follow-up carries its own `inputCells`, named per task like any
other turn — so continuing a session and attaching the piece being looked at are
two independent halves of one request, and a caller may send either without the
other. **New session** goes back to an empty page and the list. A session that
cannot take another turn — closed, or left with a transcript that did not
survive a restart — says so in the feed when the follow-up is refused.

### Status route

`GET /api/status` returns the console's absolute `artifactRoot`, its client
`protocol` (below), and a `sessions` array. Each session status carries its
lifecycle, timestamps, model, workspace, capabilities, policy, and, once a run
has started, its own `artifactRoot`. A `sessionId` query narrows that array to
the matching live session. Clients that need a run's artifacts use the session's
root when it is present and the top-level root as the console-wide fallback.

Status is read directly, with no preceding request. The top-level fields are
present even before the console has any sessions, so an unattended client can
check the route contract before starting a model turn.

### Client actions

A task started with `"clientActions": true` on `POST /api/task` offers the model
`weaver_action` for that session's turns, and opens the session with guidance on
using the Weaver's commands, which names the common ones (`looms.list`,
`loom.inspect`, `loom.open`, `loom.add`, `loom.move`, `page.write`,
`create.note`) so a simple task invokes one without listing the catalog first.
The tool takes `actions`, one to eight, in the order they should run:

- `invoke_command` with an `invocation` of
  `{ command, args, target?, approval }` runs one Weaver command: `command` is a
  catalog id, `args` its arguments (at most 2 MiB of serialized UTF-8 JSON; a
  larger call is refused before anything is delivered), `target`
  `{ loomId, expectedVersion? }` the loom it acts on, and `approval` the one its
  catalog entry names (`automatic` or `person`).
- `list_commands` with a `request` of `{ detail? }` asks for the Weaver's
  catalog, with full descriptions for up to sixteen ids named in `detail`.
- `open_loom` and `open_url`, the final-action kinds `finish_task` uses, ask the
  person to open a loom or a web address. A slash-command line (`command`) is a
  final action only and is refused here.

Each action rides the ordinary `GET /api/events` stream as a
`client_action_requested` event (`turnId`, `actionId`, `action`), and every
settlement, whether the host's answer, a timeout, or a cancel, as a
`client_action_resolved` event (`turnId`, `actionId`, `outcome`, `result?`, and
for a typed action `settlement`). A reader replaying the log treats a request as
open until a resolved event names its `actionId`.

`POST /api/client-actions` settles one, with one of two bodies:

- `{ "sessionId", "actionId", "outcome", "result" }` settles `open_loom` or
  `open_url`. `outcome` is `done`, `declined`, or `failed`; `result` is a string
  of at most 500 characters, the receipt line or the failure text.
- `{ "sessionId", "actionId", "settlement" }` settles a typed action, as
  [`src/contracts/client-command.ts`](../src/contracts/client-command.ts)
  defines it: `executed` with the command's `outcome` (or, for `list_commands`,
  the `catalog`), `declined`, or `failed_to_deliver` with
  `landed: "no" | "unknown"`. A command request is settled by an outcome, a
  decline, or a failure to deliver; a catalog request by a catalog or a failure
  to deliver; and a command that asked for the person's approval is never
  settled as having run without it. Any other pairing answers 400.

It answers 200 `{ "ok": true }`, 404 `{ "error": { "code": "unknown_action" } }`
for an id the session never issued, 409
`{ "error": { "code": "action_resolved" } }` for one already settled, and 400
for a bad body. A typed settlement the host already gave for the same action is
answered 200 again without effect, so a client that lost the acknowledgment
resends its answer after reconnecting rather than running the command again; a
different settlement for that action is `action_resolved`: command answers are
compared on the reduced event record, and catalog answers on the complete
admitted catalog. The order of object keys does not matter. An action the
console settled itself (a timeout, a cancel, or a restart) is `action_resolved`
to every later answer.

The tool returns the outcomes to the model in input order. For an executed
command the model gets the outcome's metadata — which executor answered and its
HTTP status, `ok`, `code`, `error`, `outputs`, `completed`, `mayHaveLanded`,
`bodyBytes` — and, when the body is retained, the run supplies a holder, and its
provenance can be derived, a `cfh:v:` handle to the complete JSON body. It is
held in the session's handle table as a `document` referent with label source
`command` and a `provenance` record (command, actor, optional Loom actor, target
loom, the version the command answered with, origin loom). The body and the
receipt never reach the model: the receipt is the resolved event's `result`, for
the person, and the event's `settlement` record carries a reduced outcome
summary and the handle when available; it omits fields such as `outputs` and
`completed`. A body over 256 KiB arrives omitted, with its size, and is held
nowhere; its outcome still says whether the command happened. A catalog entry
the contract refuses (a malformed entry, or an id outside the pattern) is
dropped and the rest are kept: the model reads `droppedEntries` and the first
five `droppedCommands`, and the resolved event's `result` names them; only a
settlement whose envelope is malformed answers 400. A catalog is returned to the
model, with the schemas and descriptions of entries past 32 KiB left out, except
for the commands the request named in `detail`, which are kept whole. A version
conflict is an executed command whose outcome is `ok: false`, not a failure of
the channel.

Catalog resends are compared against the complete admitted catalog, including
its schemas and descriptions, with the identity committed beside the resolved
event in the session store. An older stored catalog whose identity was not
recorded cannot be verified as a resend after restart and is `action_resolved`.

An answer may arrive while its request is still being delivered, as when a
client answers from the handler that receives the event: it is kept, its
resolved event follows the request in the log, and its 200 does not wait for
that event to be written. If that write then fails, the call fails and a restart
records the request `interrupted`. Only that answer is exempt: a handler that
awaits any other request that writes an event (another action's answer, a
cancel) from inside a delivery waits on itself.

The wait has an idle clock of five minutes, reset whenever any action of the
call settles; on expiry every unsettled action is settled as timed out (`failed`
with `result: "timeout"`, or for a typed action
`{ "status": "interrupted", "reason": "timeout" }`), and one not yet requested
is never requested. An answer that arrived before the clock ran out or the turn
was canceled is kept even while its result is still being stored. Canceling the
turn or closing the session settles every unsettled action as canceled
(`declined` with `result: "canceled"`, or `interrupted` with reason `canceled`).
A request a restart left open is never replayed: startup settles it `failed`
with `result: "interrupted"`, and a typed one with
`{ "status": "interrupted", "reason": "restart" }`. If a request's delivery
fails, the call fails: that request settles `failed` with
`result: "not delivered"` (typed:
`{ "status": "failed_to_deliver", "landed": "no" }`), a typed request delivered
before it in the same call settles
`{ "status": "interrupted", "reason": "delivery_failed" }`, since the Weaver may
already be running it, and the ones after it are never requested. The stdio
request `resolve_client_action` (same params, same error codes) reads its params
with the same reader and calls the same service method, and `start_session` and
`start_turn` take `clientActions: true` to opt in, off by default.

### Client protocol

A host declares what it needs with `protocol` on `POST /api/task`:
`{ "protocolVersion": 1, "requires": ["client_actions", "typed_commands"] }`.
The console checks it before reading anything else and before any session or
turn starts. Another version, or a required feature it does not serve, answers
409 with a body such as

```json
{
  "error": "this console speaks client protocol 1, not 2",
  "code": "protocol_mismatch",
  "protocol": {
    "protocolVersion": 1,
    "features": ["client_actions", "typed_commands", "starts_run"]
  },
  "requestedVersion": 2,
  "missing": []
}
```

where `protocol` is what the console does serve; a malformed declaration
answers 400. `requires` names what the console must be able to serve, and turns
nothing on: a session still opts in to `weaver_action` with
`clientActions: true`. An accepted task's answer, and `GET /api/status`, carry
`protocol: { "protocolVersion": 1, "features": [...] }`. A task without a
declaration requires nothing and is served as before. The stdio `start_session`
and `start_turn` take the same `protocol` param and refuse with error code
`protocol_mismatch`, the same fields in `details`; an accepted one carries the
same `protocol` echo beside the status in its result.

The features are `client_actions`, the final-action kinds above;
`typed_commands`, the typed command invocation, catalog, and settlement defined
in [`src/contracts/client-command.ts`](../src/contracts/client-command.ts); and
`browser_host`, a task's `browserHost` declaration
([Browser hosts](#browser-hosts)); and `starts_run`, a catalog entry's
`startsRun`. That marks a command which answers once its work is accepted and
names, in `outputs.run_id`, a run that can still fail; the session reads the
service's `command.run-outcome` to learn how it ended. A console without
`starts_run` refuses such an entry, so a host sends the field only to a console
that echoes the feature. Every console serves `client_actions`, `typed_commands`
and `starts_run`. The HTTP console also serves `browser_host` when it was
launched with `--allow-browser-host`; the stdio transport has no browser host. A
client ignores a feature name it does not know. A console that answers without a
`protocol` serves `client_actions` alone, and a host requiring `typed_commands`
treats it as unable to serve that host. The wire shapes are pinned by the JSON
files under
[`test/fixtures/client-command-wire/`](../test/fixtures/client-command-wire/),
which the Weaver's Swift tests read too; the two `protocol-mismatch-*` files are
the answers of a console serving `client_actions` alone.

### Cancel route

`POST /api/cancel` cancels a session's active turn. Its body names the session,
and optionally the turn and the reason:

```json
{
  "sessionId": "…",
  "turnId": "…",
  "reason": "canceled from the console page"
}
```

A cancel naming a turn is refused unless that turn is the one running, so it
cannot stop a later turn in the same session. `reason` says what stopped the
turn. It becomes the reason on the turn's `turn_canceled` event and the `detail`
the turn's result route answers with, and the run's `cancelReason` quotes it,
which is how a person reading the run later learns who stopped it. The console
page sends `canceled from the console page`. A cancel without a reason is
recorded as `canceled by a request to the console`, because nothing in the
request says who sent it. A `turnId` that is not a string, or a `reason` that is
not a non-empty string, is refused with `400`, and the turn keeps running.

### Policy route

`GET /api/policy` returns what a session started here **would** run under, which
is the same question the status route answers only for sessions that already
exist:

| field                     | value                                                                 |
| ------------------------- | --------------------------------------------------------------------- |
| `systemPromptSha256`      | SHA-256 of the seeded system prompt, or `null` when none is seeded    |
| `allowedToolIds`          | the tools a new session's policy asks for                             |
| `allowedSubagentProfiles` | the subagent profiles it authorizes                                   |
| `artifactRoot`            | where runs are filed                                                  |
| `fabricSpace`             | the space runs build in, as configured                                |
| `sessionDbPath`           | the durable session store, or `null` when sessions are held in memory |

The prompt crosses as a digest and never as text, so a client can check that
this console holds the prompt it was told to run without the prompt leaving the
process. `allowedToolIds` is what the policy asks for; the prompt loop withholds
a tool again when its backing is absent, so this says a session may reach a tool
rather than that a turn will hold it.

The route carries the space and the two host paths alongside the digest, so it
says what a session here would run under without a session having been started.

An unattended client is the caller this route is for: the measurement batch
runner refuses a whole batch when the console it found is not the cell its
`--cell-spec` names, before the first task spends anything. That file's shape is
in
[the measurement protocol](../docs/pattern-index-measurement.md#the-cell-spec).

## CFC

This surface exists partly to show CFC working, so the fabric session's runtime
runs under the `max-enforcement` posture by default rather than opting into it.
That bundle — `MAX_ENFORCEMENT_CFC_OPTIONS` in the runner's presets — sets flow
labels to `persist`, puts the write floor, policy evaluation, declared
monotonicity and label-metadata protection at `enforce`, turns trigger-read
gating on, installs the standard prompt-caveat policy, and gives the
network-fetch sinks public-only confidentiality ceilings. The server prints the
posture it resolved at startup, so what a run ran under is never a guess.

The bundle names no enforcement mode, so the session keeps the core's
`enforce-strict` pin. Each dial has a flag, and the flag wins:

| Flag                            | Environment                              | Default                            |
| ------------------------------- | ---------------------------------------- | ---------------------------------- |
| `--fabric-cfc-posture`          | `CF_HARNESS_FABRIC_CFC_POSTURE`          | `max-enforcement` (`none` to drop) |
| `--fabric-cfc-flow-labels`      | `CF_HARNESS_FABRIC_CFC_FLOW_LABELS`      | the posture's `persist`            |
| `--fabric-cfc-enforcement-mode` | `CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE` | `enforce-strict`                   |

These govern the runtime `run_pattern` deploys patterns into. The harness's own
`cfcEnforcementMode`, which governs tool policy and the sandbox, is a separate
dial and reaches every run's `policy-snapshot.json` either way.

A run ends by reading the space it wrote into for the labels it holds on the
cells the run touched, and records them as the run's `cell-labels.json` in the
same write as its outcome, so `run-state.json` carries them too. That is what a
cell chip draws its `space` row from, and what the head of the map states the
regime of — a space that could not be read is a run whose cells are
unasked-about rather than unlabelled, and a snapshot that could not be written
at all is a failure record on the run, which tells it from a run that held no
cell to ask about. The turn's run and the `delegate_task` children beneath it
each record their own as each of them ends, and the head states what every cell
on the map can be taken to mean, so a family whose runs did not all read the
space is stated as read for none of them: one member's reading cannot speak for
another member's cells. `--space-db` reaches the children as it reaches the
parent.

The read follows links. A pattern's results are their own cells, linked from the
piece that names them, and the derived label sits on the cell — so the labels of
the cells a run's own cells link to are read too, each under the path that
reached it, and so are the cells those link to in turn, up to sixteen links out.
The walk descends through the objects and arrays of a value to find the links. A
link further out than it follows is recorded unread at its path, and a walk that
has read four thousand and ninety-six documents for one cell stops and marks
that cell's labels partial.

Each cell's record also lists the path of every link the walk found, as
`linkPaths`, whether the link was followed or left unread, and whether or not
what it reaches carries a label. A reference leaves a label entry of its own
only where it carries one, so a link to a cell the space holds no label for
leaves no entry at its path or beneath it. The list is what tells that cell from
one holding no link.

It descends a bounded way, and what it does not reach it records rather than
passes over. The bounds sit far above the shape of any document a pattern writes
— sixty-four levels deep, a hundred thousand values wide — and a path below that
depth is recorded unread at the path itself, so the cells beneath it read as
nothing known. A value large enough to exhaust the node budget is a walk that
stopped before enumerating what was left, so it can name no path: it marks the
whole cell's labels partial and warns as it does, because a value that size is a
cycle far more often than it is a document. Either way, a cell the reader did
not finish never reads as a cell with no label.

It reaches one space. A reference or a link naming a space the opened file
cannot be shown to be — another space, or any space at all where the file's own
name proves no DID — is recorded as unread rather than resolved, because the id
it names may also exist here and would answer with the wrong cell's labels. A
reference is recorded unread as a whole cell; a link is recorded unread at the
path it sits at, so the cells beneath it read as nothing known rather than as
cells the space holds no label for. The database is opened read-only, and it is
found by the space the fabric session names; `--space-db` points at the file
instead, for a host whose store is not where the search looks — and a file named
for anything but its space proves no DID, so every spaced reference and link
goes unread against one. A cell the opened file holds no document for is
recorded as unread too, not as unlabeled: the run held a reference to it, so a
store with nothing at it is a store the run did not write into. A file holding
none of a run's cells is said out loud as the wrong store, with the fix beside
it.

## Reading a run

Three columns, each scrolling on its own: the runs there are, the run being
read, and the map of how it went. A turn produces a run, and the run's artifacts
are the record of it, so the same view serves a run that finished an hour ago
and one still going. The live event stream drives the status line and the
re-reads; it is not a second feed. A run records its labels in the write that
ends it, and the event that closes a turn follows that write, so the re-read the
event drives reads the snapshot rather than racing it. A run writes its
artifacts as it goes, so every completed tool call re-reads the list, the open
run and its map. The step the scrubber sits on survives the re-read.

### The runs

The left column lists every run the server has made, each named by the task it
was given, with a `delegate_task` child nested under the run that delegated to
it.

Beside them it lists the runs the agent runner made on this machine, read from
its work root (`--agent-runs-root`, `$CF_HARNESS_HOME/agent-runs` by default):
an `/ask` job's runs, under `local/<job-id>/artifacts/`, are labelled `/ask`,
and the runs of an `agent()` built-in, under `<run-key>/artifacts/`, are
labelled `agent()`. They open and map just like the console's own, but no
session holds them, so they appear here and nowhere else. A run id two roots
both hold is read from the console's own root first, then from `/ask` jobs, then
from `agent()` runs. Only checkpoints with the required run-state fields and an
ID matching their directory are listed or take precedence; malformed and
incomplete checkpoints are skipped individually. If no valid checkpoint holds an
ID, a real run directory still permits artifact and tool-output reads. Lane,
job, `artifacts` and run directories must be real directories: symlinked
descendants are skipped by both listing and resolution. A work root that does
not exist lists nothing.

### The map

The right column is the conversation, read top to bottom. A turn opens where a
person spoke; under it are the calls the agent made, each carrying how it turned
out and what CFC decided, with a delegated child's own calls nested beneath the
call that delegated. Clicking a node moves the middle column to that step —
which is how you move around a run — and clicking a node of a child opens that
child's own run.

Cells appear wherever a run touches one:

- **makes** — the call minted it, and its result addressed it.
- **reads** — the call was wired to it, labelled with the argument name that
  carried it.
- **in scope** — it arrived without this call making it: a handle handed to the
  session, or one a child's result carried back.

The map heads with the CFC regime the run ran under and with the blunt counts:
how many calls failed, how many CFC refused, and how many patterns read no cell.
That last one matters — a run whose patterns read nothing built its work from
literals rather than composing it over references, which is the opposite of what
the handle model is for.

A map spans the run **and the `delegate_task` children beneath it**, because
that is where the routing lives: a parent commonly names a cell its child
produced. Cells are keyed by the address they stand for, so a parent's token and
a child's token for one cell are one cell.

### A cell

A cell is drawn one way wherever it appears — in an argument, in a map node, in
the handles a step holds — because two sightings of one cell have to be
recognisable as one cell. The chip carries the name it goes by: the slug a
person gave it, else the handle the model held, else its address. Hovering it
gives the rest — handle, address, the shape the pattern that made it declared,
the labels below, and the step whose result minted it.

A chip holds two label facts, and the card names them apart because they answer
different questions:

- **cfc** — the atoms the sandbox's invocation context recorded on the arguments
  of the call this sighting belongs to: confidentiality taint from
  `cfcInputLabels`, and the prompt slot's influence as integrity from
  `promptSlotInfluenceLabels`. What one call saw crossing into it. The count on
  the chip is this one.
- **space** — the confidentiality and integrity atoms the space stores for the
  cell itself, read from the space the run wrote into, with the labelled paths
  read path by path and the origin of each beside it.

An atom is not a claim that the value was computed from something confidential.
A value's label can be the join of the fields of the object it was reached
through, so a plain input reached through a labelled object carries an atom
having been derived from nothing. What separates the two is the space's own
account of where the value came from, and the chip wears it as a second state: a
**derived** cell — one the space says was computed from what a function read —
is colored apart from a merely labelled one, and its card names the
implementation that produced it under `transformed by`.

A cell whose card says the space holds no label for it is saying what the space
holds, and only a cell read whole says it. A cell whose card says no label was
read for it is saying nothing was read there, which is a different thing: either
the run's labels name the cell nowhere, or the reading covered part of it. Where
it covered part of it, a **reading** row says which part it missed and what a
path with no entry means under it — `read but for` the paths it declined to
follow, each named, with every other path read; or `did not finish`, which names
no path at all, because what it missed it never reached. The chip cannot tell on
its own whether a cell went unnamed because the space was never read. The head
of the map carries that: `cell labels read` with how many of the cells it read
carry one, `cell labels unavailable` with why, or `cell labels not read`. Where
a cell of the run was read only in part it heads `cell labels read in part`
instead, and says how many, because the count beside it is then a floor rather
than a total. Read an empty chip against that head — under a run whose flow
labels are `off`, or one whose space could not be read, an empty chip is a
record of what the run recorded rather than a cell with nothing to hide.

### The run's own panes

- **Timeline** — the run step by step, scrubbed with arrow keys or the slider. A
  tool call and the result answering it are one step. A coloured dot on each
  step in the rail says how it turned out: green for a result the tool called
  `ok`, red for one it called an error, amber for a call CFC denied. A call
  whose result CFC withheld the values of is green: it ran and answered.

  A step leads with what it was given and what it holds, and the payloads come
  after:

  - **handles in scope** — every cell live by that point, the ones the step
    introduced marked.
  - **arguments** — each one read as what it is. A reference is a cell chip and
    leads back to the step that produced it; both spellings resolve alike, since
    `run_pattern` takes a `cfh:a:` token or a whole link and they name one cell.
    A plain value says it is a value.
  - **cfc** — the decision recorded for that call: allowed, denied, or withheld,
    its effect class, and the reason codes behind it. A withheld decision is a
    confidentiality boundary holding back the values of a result the call did
    return, so the count of the positions it held back sits beside it and the
    step itself stays the success its answer states; the dot goes amber only for
    a call that did not run. Which of the three it is comes from the `release`
    record's own reason code wherever a boundary decided, not from the outcome
    word the run persisted beside it — the same field AUD-16 counts — so a run
    recorded before that word existed reads here as what its boundary actually
    decided. A policy event appears beside the decision, which is how a call CFC
    _allowed_ but whose _observation_ it refused reads as the two separate facts
    it is. The flow labels the runtime computed for each input position appear
    here too, and beside them the prompt slot's influence on each input it
    shaped, as integrity.
  - **disclosure** — how many bytes the result let across as a plain value, how
    many positions it sealed behind a reference, and the longest run of numbers
    it carried. A long numeric run is called out, in the rail as well: the
    harness seals a string the schema does not pin to an enum or a const, but it
    never seals a number, so an array of them carries whatever its author chose
    to encode.

  Then the call's input and model-facing output as formatted JSON, with long
  lines scrolling inside their block rather than widening the page. Beside the
  output, an omission block expands to the full artifact positions named by
  `transcript-omissions.json`, each labeled by its omission rule.
  `artifact-only` reads **kept on the artifact, not sent to the model**;
  `observation-denied` reads **withheld by policy**, as do release refusals on
  the CFC line. The block includes a short excerpt of the recorded result the
  model received. CFC denials render a redaction marker. Scrubbed Fabric
  identifiers are shown with `[fabric-id]` in place of their values when the
  artifact position is available; that fixed marker stands in alone when it is
  not. A legacy result with no omission record says so instead of inferring
  omissions from the full result.

  Superseded `run_pattern` source is an assistant argument rather than a tool
  result, so it is outside the omission record. Where its marker appears, the
  Timeline says **source replaced by a later attempt** and directs the reader to
  the run-pattern-source sidecar named by that marker.

  A `delegate_task` step names the child it started; opening that child in the
  rail reads its own timeline.
- **Patterns** — the pattern-shaped work. Every `run_pattern` attempt in order
  with the source it submitted and, for one the compiler refused, the diagnostic
  — so the compile-error and fix rounds are legible rather than lost. Alongside
  them: what `search_patterns` matched and with what score, what
  `record_feedback` reported, and every address `assign_slug` named.
- **Tool outputs** — the full persisted tool-result artifacts, including fields
  the model-facing rendering omitted.
- **Artifacts** — the run's own records: `run-state.json`, `transcript.json`,
  `transcript-omissions.json`, `run-report.json`, the policy snapshot and trace,
  the capability snapshot, the cell labels read back from the space, and the
  skill registry and activations, whichever the run wrote.

Handle scope is reconstructed rather than recorded. A run keeps one handle
table, its last, so the timeline takes a handle to be in scope from the step its
token first appears in — the order the model met them in, which is the order
that matters for reading a run back.

## The Index view

The header switches between **Runs** — everything above — and **Index**, which
reads the pattern index the server was configured with. The view is named in the
address as `?view=index`, so it is a page to reload into and to link someone at.
It needs `--pattern-index-url`; without one, the route it reads through answers
404 saying the server was started without an index, and the view shows that.

The page holds no key and addresses no host but this server. It posts a function
name to `/api/index/call`, and the server signs the request with the fabric
identity and sends it — so the index sees the operator's own identity, the same
principal a run writes with. Three functions are reachable, all of them reads:
`listPatterns`, `getPattern` and `searchPatterns`. Anything else — a
publication, a recorded event, a read of an event stream such as `listEvents` —
is refused by name before the index is touched, and the request the server sends
is composed field by field rather than forwarded, so nothing extra survives the
crossing. `searchPatterns` answers with the index's own
[successor resolution](../README.md#pattern-generations-in-search); the listing
and exact-ID reads retain their individual generation records. Event badges
count only that generation's own events, one badge per event type; the index
reports how many of each type a pattern collected, not who recorded them. When
the index supplies inherited evidence, the score separately identifies its
inherited portion, predecessor, and publication cutoff. Event counts come from
the listing. Opening a pattern calls `getPattern` without `includeSource` for
its metadata, schemas and dependencies; a pattern's source is read through the
CLI.

The route sits under `/api/`, so it is behind the same `Host` gate as the rest.

Voting and owner retraction have dedicated write routes:
`POST /api/index/feedback` and `POST /api/index/retract`, below. Neither is
reachable through the read allowlist.

Two panes:

- **Patterns** — every pattern the index lists to this identity, by score. A row
  carries the pattern id, its description, its owner, its hashtags, a badge per
  event type, its listing state, the weighted score those counts produce, and
  when it was created; the weights themselves are printed beside the heading.
  The owner is the `handle` the index gives the author, a pseudonym such as
  `p-3kq9w2x7mz`, marked **you** when the index answers `mine: true`. The
  listing column joins the pattern's `listing` state (`not_requested`,
  `pending`, `passed`, `held` or `error`) with its `bucket` and its `hidden` and
  `grandfathered` flags when the index sends them. Opening a row reads that
  pattern's owner, its argument and result schemas, and its dependencies. Every
  identifier is a button that copies the whole of itself.
- **Search** — the query the runtime's `search_patterns` would make, run by
  hand. Tags, free text and a limit compose a request, and the request is shown
  beside the results, because what the pane is for is how the index answers
  rather than what it answered once. Each hit reads `matched/asked` on its text
  terms: matching is disjunctive and ranked, so the ratio is what says how close
  a hit is.

## Voting on a pattern

`POST /api/index/feedback` records one vote on a published pattern. The body is
a pattern id and a verdict and nothing else:

```json
{ "patternId": "ss-2w4nQ8", "verdict": "up" }
```

An `up` is recorded as a `thumbs_up` and a `down` as a `thumbs_down`, through
the same verdict mapping the `record_feedback` tool records through. The index
client adds the author as `did` from its signing identity: the console's DID for
this route, and the run's DID for the harness tool. Neither the browser nor the
model chooses that field. The server returns the author as `recordedBy`:

```json
{
  "patternId": "ss-2w4nQ8",
  "eventType": "thumbs_up",
  "recordedBy": "did:key:z…"
}
```

The console and the runs it launches use the same configured Fabric keyfile.
Their author DIDs therefore match. A DID identifies the key that recorded a
vote; it does not certify that a human chose the verdict. Distinguishing those
actors requires distinct held identities, not a caller-supplied human flag.

The index ranks on these votes, so a pattern that keeps disappointing stops
being offered first and one that keeps working is offered sooner. That is why
this is a route and not a page control: whoever is working with a pattern votes
on it from wherever they are working, and Weaver's command pill is the first
such caller.

The route answers 400 for a body naming no pattern or a verdict that is neither
`up` nor `down`, 503 when this server was started without `--pattern-index-url`,
and the index's own status when the index faulted the call. Nothing is recorded
in any of those cases. Like the read route, it is under `/api/` and behind the
same `Host` gate, and takes one bare request with no cookie and no preceding
one.

### Index service contract for authors

The cloud function implementation is outside this checkout. Its matching
contract is:

- `recordEvent` accepts `{ patternId, eventType }` signed with CF1, and drops a
  `did` or `note` the request carries. `PatternIndexClient` still sends `did`,
  which an older deployment checks against the signer. It attributes the event
  to the signer's member and stores only a per-lineage actor hash and a day, so
  no stored field names the author or links their events across patterns.
- `listPatterns` returns each pattern's `events` as counts by event type on that
  exact generation, excluding inherited evidence, with no breakdown by author.
  Each pattern names its author by `handle`, a pseudonym stable on that index,
  and carries `mine: true` when the caller is that author; its standing in
  discovery arrives as `listing`, `listed`, `bucket`, `hidden` and
  `grandfathered`. `getPattern` names its author the same way.
- `listEvents` answers HTTP 410: the index keeps no per-author event stream. The
  console's read allowlist leaves it out, so the page cannot ask for it, and
  `PatternIndexClient.listEvents()` is deprecated for the same reason.

## Retracting an owned generation

This route consumes the external index service contract described below for
ownership, successor eligibility, discovery, receipts, and error statuses. The
console forwards those decisions; verifying the deployed service requires an
index-side check.

`POST /api/index/retract` retires a pattern in favor of an existing same-owner
direct successor. It does not delete a standalone entry: a successor is
required, including for a non-discoverable probe. The request names both index
identities and a nonempty reason:

```json
{
  "patternId": "<recorded pattern identity>",
  "successorPatternId": "<direct successor identity>",
  "reason": "Superseded by the corrected reader"
}
```

For a harness-authored pattern, use `patternPublication.patternId` from its
`run_pattern` output, available through
`GET /api/runs/<runId>/tool-outputs/<filename>.json`. The publishing attempt can
belong to a child run. Use that recorded index identity, not the piece id, slug,
or a hash reconstructed from source. A `queued` receipt establishes the intended
identity, not publication success; the index can still return 404.

The server composes only those three fields and signs with its configured Fabric
identity. The index verifies ownership; a caller cannot supply another owner or
elevate the signer through request fields. The successor must directly name the
retired pattern in `priorPatternId` and must not itself be retracted. The index
removes the retired generation from search and list results while retaining
source and events; exact-ID reads and existing imports continue to work.

HTTP 200 carries the index receipt: `patternId`, `status: "retracted"`,
`successorPatternId`, `retractionReason`, `retractedBy`, `retractedAt`,
`discoverable: false`, and `changed`. An identical repeat returns
`changed: false` with the original timestamp. The route returns 400 for missing
fields or malformed JSON and 503 without an index configuration. It preserves
the index's 4xx status: 403 for a non-owner, 404 for a missing generation, 400
for an unrelated successor, and 409 for a conflicting retraction. Upstream or
host failures return 502. Error responses retain stable messages without
exposing index response bodies or host details. The console's ordinary Host and
JSON-content-type gates apply.

## How the configuration reaches the run

This server resolves its flags and environment into a `HarnessSessionConfig` —
the same description the batch CLI resolves argv into — and
`src/session-assembly.ts` turns that into the run. So a capability the CLI can
configure is configurable here under the same name, and the two surfaces cannot
drift apart over what a session is.

The tools a session offers are derived from what it can back rather than listed
here: the default surface plus `run_pattern`, `assign_slug`, and `resolve_piece`
for a fabric session, `search_patterns` and `record_feedback` for an index,
`search_skills` for a registry, and `acquire_skill` for a run holding both. A
tool whose backing is absent is not offered, rather than offered and failing.

Each turn is its own run, so what that run holds is established per turn and
announced in the messages it opens with: the skills registry scanned from the
skills root, the well-known grants of the session's space — which is what lets a
task explore what the space holds — and the input cells the request attached.

## Connector grants

A console launched against a loom instance grants every session it runs the
connector databases that instance has injected, beside the piece registry. That
is what lets a bare task reach the fabric's own mail and bank data without the
caller attaching anything: a request that names no `inputCells` at all still
opens holding them.

A grant is named by its Loom connection, with `#companion_key` appended for a
second store on that connection. All declared CFC classes are separate metadata:
the prompt describes `gmail-work (email)` or `readwise (document)`, and a
companion as `gmail-work / calendar (calendar)`. A store declaring both
`message` and `call` is granted with both classes. Connections sharing a class
remain separately reachable. Two of the instance's records decide that, and the
launcher reads both. `sqlite-injection/handles.json` — the receipt loom's daemon
writes, and what `loom connector handles` prints — says which handles exist and
what each one's reference is, and records no class. `pieces.json` declares each
connector piece's `sqlite_sources`, whose table contract carries the per-column
`ifc` the daemon seeded, and that is where the class is written down. They join
on the piece, connection, and optional companion key Loom names in both.
Repeated receipts for the same connection/store and reference yield one grant,
described with every class any declaring piece's contract names. Conflicting
references for that store are reported and withheld. Grants carry the class list
as `cfcClasses`; persisted grants with a singular `cfcClass` or a class as their
name remain readable.

The session description carries the receipt's account identity, physical row
count, and newest record observation time. Counts come from linked `sources`
rows joined by piece, connection, and companion key. They include metadata and
history across the declared tables, so they are not a count of current events or
query-visible rows. Missing, invalid, or conflicting counts remain unknown; zero
means the count succeeded and found no rows.

Account metadata comes from the source row's `viewer` object: `kind`,
`source_id`, `email`, `label`, and `absent_reason`. An `account` identity
prefers the provider's viewer ID, then its login address, then its display
label; a null email means that account has no email address. The internal
`account_id` is not included in the description. A `none` identity says "no
account" with its reason; only an explicit `unknown` identity says "unknown". A
null or absent viewer says the identity was not recorded in the receipt. When
there is no source row, the launcher reads the handle's `viewer` object. It
reads no connection configuration or authentication file.

Repeated source or handle receipts must agree on each metadata field. A count
disagreement leaves the count unknown; an account disagreement is described as
conflicting receipts, distinct from an unrecorded or explicitly unknown
identity. An observation disagreement reports `conflicting-receipts` rather than
choosing one timestamp. Fields the receipts agree on remain available.

The source row's `newest_observed_at` is when Loom observed the newest record,
not the content's timestamp or the receipt's `written_at`. When no observation
time is available, `newest_observed_at_reason` distinguishes `no-rows` (an empty
store) from an unavailable measurement such as `no-observed-at-column`,
`row-count-unsupported`, `query-failed`, or `not-linked`. Receipts without these
additive fields describe the observation time as unknown. Timestamps require an
ISO8601 date and time with an explicit zone and are displayed in UTC. This
metadata survives launcher serialization, grant minting, and session
restoration.

What a grant does not do is decide anything a reference does not already decide.
It discloses a token and a harness-authored sentence; the address stays
trusted-side, `describe_handle` answers shape from the cell, and reading
anything behind the token means running a pattern over it, where CFC rules as it
does for every other flow.

Four cases the launch printout states rather than resolving silently:

- A handle whose declared contract declares no confidentiality (no per-column
  `ifc.confidentiality` and no `rowLabel` confidentiality; integrity alone does
  not count) is printed as `grant <connection>  (none: <reason>)` and is not
  granted. A contract that declares confidentiality but names no `Resource`
  class is granted under its connection, described with no class.
- A handle whose declared contract carries an invalid `rowLabel` (one the
  runner's `validateRowLabelSpec` rejects) is printed the same way, with the
  validator's reason, and is not granted, even when another table declares
  confidentiality: the runner refuses every read of such a database.
- An ambiguous store identity or invalid connection name, companion key, or
  class is reported with the deciding record and a remedy.
- A receipt that does not parse refuses the launch. A console that came up
  holding no grants while its report claimed two is the silent misconfiguration
  this launch path exists to rule out; an absent receipt, by contrast, is simply
  an instance that has injected nothing yet.

`/api/task` answers 400 when a request's `inputCells` name something the console
already grants, naming both the word and the connection behind the grant: the
caller cannot see the grants, so a collision is the console's to explain.
