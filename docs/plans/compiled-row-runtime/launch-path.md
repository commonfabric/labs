# Proposal: how an instance of the compiled row runtime is launched

Status: accepted by the owner on 2026-12-13, to be built before the cutover
decision. This document changes no requirement and no work package.
["Changes this asks of the specification and the plan"](#changes-this-asks-of-the-specification-and-the-plan)
lists the changes, and each is made in the pull request that builds what it
describes.

This proposal says in what form a person starts an instance of
[the compiled row runtime](../../specs/compiled-row-runtime/README.md) from
this repository: which programs exist, how the browser's files are built and
served, what one command a developer types, what a deployment installs, what a
first run sets up, how the agent harness is pointed at a server, and which
names are taken until [the cutover](m12-cutover.md).

It follows one direction from the owner: Deno is used at most to bundle the
browser's files, and the command line is a binary named `cf-row`.

[The launch path record](../../history/development/2026-12-13-compiled-row-runtime-launch-path/launch-path-evidence.md)
holds what the implementation built and what ran when each piece was started
by hand, with the commands. Where this proposal says "the record", it means
that document.

## The proposal in short

- **One binary.** `cf-row` is the command line, the server host
  (`cf-row serve`), and the compile worker the server starts for an isolated
  compile.
- **Browser files are a directory that a build step writes.** Deno bundles
  them at build time. A release build of `cf-row` embeds the directory. No
  Deno process runs beside a server.
- **One command for a developer.** `bin/cf-row dev` builds what is stale,
  sets up a deployment on the loopback address, starts it, and prints the
  address to open and the key file to sign in with.
- **A deployment is one file, one directory, and one secret.** The `cf-row`
  binary, a data directory, and the deployment's seed.
- **A first run is two explicit commands and no step inside `serve`.**
  `cf-row init` writes what a server needs before it starts.
  `cf-row home setup` creates a person's home space as that person, on a
  session.
- **The agent harness takes no selector for this engine.** The address it is
  given selects the row client. Two new settings carry what a row session
  needs that today's settings do not: the agent's delegation and the
  deployment's identifier.
- **Nothing collides before the cutover.** The names in use until then are
  `cf-row`, `CF_ROW_*`, `~/.cf-row/`, port 8090, and the `/row/` routes.

## The programs

Three programs are built today: the server host, the command line, and the
compiler, which the server finds beside its own executable when it compiles
in the isolated mode
([SERVER-50](../../specs/compiled-row-runtime/11-server-host.md#compiling)).

| Option | Cost |
| --- | --- |
| Three binaries | Three names to install and to document. The server finds the compiler by its file name in the server's own directory. A server, a command line, and a compiler from different commits can be installed together. |
| One binary, `cf-row`, with `serve` and a hidden `compile-worker` subcommand that the server starts by running its own executable | The wording of two requirements changes. The command line links the server host. |

**Pick: one binary.** The command line already links the store, the executor,
and the compiler, because `cf-row test` runs a pattern's tests in its own
process
([LIFE-78](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#pattern-tests)),
so the server host adds little to it. The compile worker stays a child
process that is started with an empty environment and denied the file system
and the network, as SERVER-51 requires. What changes is which file the server
starts.

### Putting it on the path

| Option | Cost |
| --- | --- |
| `cargo install --path runtime/core/cf-row` | It installs a copy, and the copy is not rebuilt when the checkout changes. |
| A wrapper that calls `cargo run` | Cargo checks the whole workspace before every command. The record measured about a second for a command the binary runs in a few hundredths of one. |
| `bin/cf-row`, a wrapper modeled on `bin/cf`: it finds the nearest checkout, rebuilds when a source file is newer than the binary, and then runs the binary | One script to keep. |

**Pick: the `bin/cf-row` wrapper.** A release build is what a deployment
installs, and the wrapper is what a developer has on the path.

## Browser files

### How the server gets them

| Option | Cost |
| --- | --- |
| The server reads a directory | A deployment installs a directory beside the binary, and the two can be from different commits. |
| The binary embeds them in every build | Every change to a client file links the binary again, and a build of the server needs the bundler. |
| A separate process serves them during development | A second process, which today is Deno. The shell's sign-in requires the server's own origin. |

**Pick: a directory, which a release build embeds.** The server serves the
directory it is given. A build with the cargo feature for it embeds that
directory, and at start it copies the embedded build into the data directory
beside the builds already there, so a build stays served for the session
lifetime after a newer one replaces it
([CONN-20](../../specs/compiled-row-runtime/17-connection-and-compatibility.md#builds-and-assets)).
A deployment then installs one file. The deployment of the runtime being
replaced works the same way: its server binary embeds the shell.

### How they are built

The WebAssembly core is built by cargo, and `wasm-opt` and a Python script
then reduce its size. The JavaScript is TypeScript that imports the
workspace's packages by alias and nine packages from npm, and some of the
kept components use standard decorators.

| Option | Cost |
| --- | --- |
| Native modules with no bundler | TypeScript still has to be compiled. A page loads several hundred files. The build manifest lists four files. |
| A bundler in Rust, run by cargo | It has to resolve the workspace's aliases and npm packages without Deno, and lower standard decorators. Neither is shown to work. The build manifest's writer moves to Rust. |
| Deno as the bundler, in one build script | Deno is needed to build. |

**Pick: Deno as the bundler, at build time only.** One script,
`deno task row-assets`, writes the directory: the WebAssembly core, the page,
the main bundle, the worker, and the build manifest. It bundles the row
shell's entry on its own and does not run the build of the shell being
replaced.

Whether Deno can be left out entirely depends on the step:

- **To run and to deploy: yes.** The record shows a browser signing in to a
  page that the Rust server served with no Deno process running.
- **To build the browser files: not yet.** It needs the second option above,
  which is three pieces of work: module resolution without Deno, a bundler
  that lowers standard decorators, and the manifest's writer in Rust. This
  proposal leaves that work for after the cutover, and nothing here waits
  for it.
- **To run the agent harness and the mount: no**, while D35 stands as
  proposed. Both keep the TypeScript row client, so both are Deno programs
  when they run. ["The agent harness"](#the-agent-harness) holds the
  owner's ruling on it.

## One command for a developer

```bash
bin/cf-row dev
```

It does the following in order, and each step is a command a person can run
alone:

1. `deno task row-assets` builds the browser files when a source is newer
   than the directory.
2. `cf-row keygen ~/.cf-row/dev.key` makes the developer's key when the file
   does not exist.
3. `cf-row init .cf-row/dev --creator-key ~/.cf-row/dev.key` writes a
   deployment directory when it does not exist: a seed, a configuration
   file, and a creation policy that lets that one key create spaces.
4. `cf-row serve .cf-row/dev --assets runtime/core/target/row-assets` starts
   the server on the loopback address.
5. `cf-row home setup patterns-row/system/home/main.tsx` creates the
   developer's home space and its root instance when the home space does not
   exist.

It then prints the address to open and the path of the key file to sign in
with, and it stops the server when it is interrupted.

For iteration:

- **A client file.** `deno task row-assets --watch` writes a new build when a
  source changes. A server started by `dev` reads the build manifest again
  when the file changes. A server started any other way reads builds when it
  starts.
- **A pattern.** `cf-row save SPACE main.tsx --lock pattern.lock --watch`
  saves when a file of the bundle changes, and `cf-row test` runs the
  pattern's tests with no server.

## Deployment

A deployment installs:

- the `cf-row` binary, built in continuous integration with the browser
  files embedded, the way that pipeline builds the server binary of the
  runtime being replaced
- a data directory
- a configuration file, with an override per setting from the environment
  ([SERVER-42](../../specs/compiled-row-runtime/11-server-host.md#configuration-deployment-and-backup))
- the deployment's seed, as a file that the configuration names and that the
  deployment mounts as a secret

TLS ends at a proxy in front of the server, and the configuration states the
authority that clients use. The process manager reads `/health`.

`cf-row init` is run once per deployment, by the operator. It is not a step of
`serve`: a server that lacks its signing key does not start
([CONN-23](../../specs/compiled-row-runtime/17-connection-and-compatibility.md#the-server-description)).

## First run

| What | Who makes it | How |
| --- | --- | --- |
| The deployment's seed | The operator | `cf-row init` |
| The creation policy, which bounds who creates a space ([SPACE-5](../../specs/compiled-row-runtime/21-spaces-and-membership.md#what-a-space-is)) | The operator | `cf-row init`, then the configuration |
| A person's key | The person | `cf-row keygen`, or the shell's sign-in |
| A person's home space and its root instance | The person, on a session | `cf-row home setup`, or the shell at first sign-in |
| Any other space and instance | A member, on a session | `cf-row create`, `save`, `instantiate` |

The server creates no home space and makes no root instance
([SERVER-56](../../specs/compiled-row-runtime/11-server-host.md#compiling)),
and its configuration names no owner, no space, and no plan (CONN-23). So
setting up a home is a client's work. `cf-row home setup ENTRY` does, as the
person, the steps the record ran by hand: compile the entry to learn its
lineage, send `create` with a genesis that names that lineage, save the
bundle, and make the root instance.

The shell offers no development signer. A page that ships with the runtime
authenticates the way the product does
([CLIENT-13](../../specs/compiled-row-runtime/09-client-and-rendering.md)),
so a developer signs in with the key file that `dev` printed.

## The agent harness

The agent harness is a row client with a key of its own, which acts for a
person under a delegation
([the agent harness](../../specs/compiled-row-runtime/24-surfaces.md#the-agent-harness)).
It is a TypeScript program that Deno runs, and D35 as proposed keeps it on the
TypeScript row client.

### How a run selects this engine

| Option | Cost |
| --- | --- |
| A separate entry: `--backend row run.json` | It is a second program. It takes a file with a fixed list of operations and starts no model, so the harness's model loop cannot reach a row server through it. |
| A selector on the ordinary run: `--fabric-backend row`, with `CF_HARNESS_FABRIC_BACKEND` as its default | The setting repeats what the target already states, it can disagree with the server it is pointed at, and it is one more name to remove at the cutover. |
| No selector. The target selects: a run whose `--fabric-space` is an address of this engine opens a row session | The harness has to tell the two kinds of target apart, and it refuses a target whose server is not of this engine. |

**Pick: no selector.** An address of this engine holds its server
([D24](../../specs/compiled-row-runtime/README.md#decisions)), so the address
is enough to select the client. The harness reads the server description at
the address's authority
([CONN-3](../../specs/compiled-row-runtime/17-connection-and-compatibility.md#the-server-description))
and fails with a message when there is none. It does not fall back to the
other client. This is the rule
[the execution document](execution.md) already states for an adapter in a
tool: the tool selects it only when it connects to a server of this engine.
At the cutover the other branch is deleted and no setting is left over.

So selecting the engine needs no new flag and no new environment variable.
A run does need two things that today's settings do not carry, the agent's
delegation and the deployment's identifier. Each is one new setting with a
default from the environment, and the existing setting for the key takes a
key in this engine's form:

| Setting | Default from | What it carries |
| --- | --- | --- |
| `--fabric-space ADDRESS` (exists) | `CF_HARNESS_FABRIC_SPACE` | The target: a space's address ending in an instance, a bound name, `~root`, or `~space`. `--fabric-api-url` is refused beside it, because the address holds the authority. |
| `--fabric-identity FILE` (exists) | `CF_HARNESS_FABRIC_IDENTITY` | The agent's own key, in the form `cf-row keygen` writes. A key file of the runtime being replaced is refused with a message. |
| `--fabric-delegation FILE` (new, repeatable) | `CF_HARNESS_FABRIC_DELEGATION` | The `acts-for` chain from the person to the agent, in issuer order, each file as `cf-row delegation issue --out` writes it. It is the same input as `cf-row --delegation`. |
| `--fabric-deployment DID` (new, required) | `CF_HARNESS_FABRIC_DEPLOYMENT` | The deployment's identifier. The session refuses a server whose description states another. `cf-row --deployment` carries the same value and is optional there. It is required here because no person is present to see which server a run reached. |
| `--max-confidentiality JSON` (exists) | none | The run's read ceiling. The row session states it as its bound on reads when it opens ([IDENT-17](../../specs/compiled-row-runtime/22-identity-and-delegation.md)). |

The directory that holds proposals for a person's review
([EFFECT-45](../../specs/compiled-row-runtime/10-effects-and-agents.md)) is a
directory under the harness's home, and is not a setting.

A run on a row session builds its tools from what the target's interface
describes, and the tools that are fixed for the runtime being replaced are
absent from it.

### What a developer types

`bin/cf-row dev --agent` also makes an agent key and an `acts-for` link from
the developer's key, scoped to the spaces of the development deployment and
expiring in a day, and prints the four environment variables. By hand it is:

```bash
cf-row keygen ~/.cf-row/agent.key
```

```bash
cf-row delegation issue HOME AGENT_DID --acts-for --expires MS \
  --out ~/.cf-row/agent.link
```

```bash
CF_HARNESS_FABRIC_SPACE=ADDRESS \
CF_HARNESS_FABRIC_DEPLOYMENT=DID \
CF_HARNESS_FABRIC_IDENTITY=~/.cf-row/agent.key \
CF_HARNESS_FABRIC_DELEGATION=~/.cf-row/agent.link \
deno task run -- --model-provider NAME --prompt TEXT
```

The first two commands exist and are in the record. The settings in the
third are this proposal. The harness is started from `runtime/cf-harness`
with the arguments it takes today.

### Deno when the harness runs

The owner's direction is that Deno is used at most to bundle the browser's
files. The harness is the one program on this path that needs Deno while it
runs, and the mount is in the same position.

| Option | Cost |
| --- | --- |
| The harness stays a Deno program | Deno is installed wherever an agent runs. |
| The harness is compiled to one file with `deno compile` for a deployment | Deno is still what runs it. A machine that runs agents needs no Deno installed. Not tried. |
| The harness is rewritten in Rust on the client library | The harness holds the model providers, the sandbox, the console, and its own enforcement of labels. It is a rewrite of a product, and D35 would change. |

**Ruled by the owner on 2026-12-13: the harness stays a Deno program.** The
direction covers the server, the command line, and what a browser loads. The
mount has no ruling and stays a Deno program as D35 proposes.

### The file of operations

The entry `--backend row run.json` is not kept as a way to launch the
harness. `cf-row` sends each of its operations with `--delegation`. What it
exercises that `cf-row` does not, the harness's own checks before a result
reaches a model, is covered by the adapter's tests, and the file of
operations moves beside them as a test driver.

## Coexistence until the cutover

The two runtimes are developed and run side by side until
[M12](m12-cutover.md). These names are in use for this engine and none is
used by the runtime being replaced:

| Kind | This engine | The runtime being replaced |
| --- | --- | --- |
| Command line | `cf-row`, `bin/cf-row` | `cf`, `bin/cf` |
| Environment | `CF_ROW_*` | others |
| State under the home directory | `~/.cf-row/` | others |
| Port | 8090 | 8000 and 5173 |
| Routes in the shell | `/row/` | others |
| Patterns | `patterns-row/` | `patterns/` |
| Packages | `runtime/core/`, `runtime/row-client/` | others |
| Root tasks | names that start with `row-` | others |

`ports.json` gains `"row": 8090`, so a project that computes offsets from it
offsets this server too.

At the cutover `cf-row` is installed as `cf` (D35), `bin/cf-row` replaces
`bin/cf`, `patterns-row/` replaces `patterns/`, and the route prefix, the
environment prefix, and the state directory are renamed in the same change.

## The recommended path

For a developer, once the work below is done:

```bash
bin/cf-row dev
```

For a deployment:

```bash
cf-row init /var/lib/cf-row --creator-key OPERATOR.key
```

```bash
cf-row serve /var/lib/cf-row
```

For a person's first use of a deployment from a terminal:

```bash
cf-row keygen ~/.cf-row/me.key
```

```bash
cf-row home setup patterns-row/system/home/main.tsx
```

Of the subcommands on this page, `keygen`, `create`, `save`, `instantiate`,
`delegation issue`, and `test` exist. `serve`, `init`, `dev`, `home setup`,
the `--watch` option of `save`, and the task `row-assets` are this proposal.

## Options not taken

| Option | Why not |
| --- | --- |
| Three binaries | Three names, a lookup by file name, and installs from different commits |
| `cargo install --path` | The installed copy is not rebuilt when the checkout changes |
| A wrapper that calls `cargo run` | About a second added to every command |
| Browser files embedded in every build | A change to a client file links the binary again, and the server's build needs the bundler |
| A separate process that serves the browser files | A Deno process at run time, and the shell's sign-in needs the server's origin |
| Native modules with no bundler | TypeScript still needs compiling, a page loads hundreds of files, and the manifest lists four |
| A bundler in Rust, now | Module resolution and decorators are not shown to work, and nothing waits on it |
| A server that makes its own seed, or a home | CONN-23 and SERVER-56 |
| A development signer in the shell | CLIENT-13 |
| A flag or an environment variable that selects the harness's client | It repeats what the address states and can disagree with the server |
| `--backend row run.json` as the harness's entry | It starts no model |
| The harness in Rust, now | A rewrite of a product that nothing on this path waits on |

## Work this needs, in order

Each item says what has to become true. The record holds the observation
behind it.

1. **The server compiles the Home and FabriChat row patterns.** A `save` of
   either is refused with no class and no diagnostic, so a home's root
   pattern cannot be installed on a session. A refusal carries its class and
   the compiler's diagnostics.
2. **One page joins the shell's sign-in to the worker and the core**, so the
   shell renders a pattern's interface. Today only a test page does.
3. **`deno task row-assets` writes the product's browser files** and the
   build manifest, and the formats and profiles in the manifest come from
   one source that the server also reads.
4. **The server serves the page correctly.** Every route of the shell
   returns the page of a listed build. The files at the root are the files
   the manifest lists. Responses are compressed. A server started by `dev`
   reads a new build without a restart.
5. **`cf-row serve` and `cf-row init` exist**, the compile worker is a
   subcommand, and each setting has an override from the environment.
6. **`cf-row home setup` exists**, `save` writes the lock file it is given,
   and the creation policy can state a bound for every principal as well as
   for a named one.
7. **The shell's sign-in is decided.** Choosing a key file is the only
   sign-in the shell has today. Whether a deployment needs another is for
   the client module to state before the shell ships.
8. **The agent harness's ordinary run opens a row session** from the
   settings above, and its model loop gets its tools from the adapter.
9. **The tests that start a server pass, and continuous integration runs
   them.** That covers the shell's browser test, the harness adapter's
   tests, which sit outside the directories the package's test task names,
   and a job that builds the browser files and starts the server with them.
10. **`bin/cf-row`, `cf-row dev`, and the entry in `ports.json` exist**, and
    the documents state one port.
11. **One command line is left for this engine.** The `cf row` group inside
    the command line being replaced is removed, and the transition tool
    writes a configuration the server accepts.

Two observations in the record belong to no item here and are worth a look
by whoever owns them: a verb whose handler takes a record with one named
field is described with an argument named `0`, and the WebAssembly build is
over its size ceiling when `wasm-opt` is not installed.

## Changes this asks of the specification and the plan

None is made by this document.

- **D35 and SERVER-51.** State that the server host and the compile worker
  are entry points of the command line's binary, and that the child process
  of an isolated compile is that binary. Give D35 and D36 rows in
  [the decision register](../../specs/compiled-row-runtime/decisions.md),
  which has none for either.
- **D35, on Deno.** State that the agent harness is a Deno program when it
  runs, as the owner ruled, and that the mount is one as proposed.
- **A new decision.** Deno is used to bundle the browser's files when they
  are built. No server, no command of `cf-row`, and nothing a browser loads
  needs Deno to run.
- **Module 17.** Add a requirement for how the page is served: every route
  of the shell returns the page of a build the description lists, and the
  page loads its files from locations that hold their digests. No
  requirement covers this today.
- **SERVER-42 and T-CONN-13.** List the settings a server has: the directory
  of browser files, the origins allowed in development, the authority behind
  a proxy, the feature lists, and the creation policy. State the override
  per setting.
- **LIFE-53 and LIFE-75.** Add `serve`, `init`, `dev`, and `home setup`, or
  name them commands of the host as FOLLOW-54 names the operator's command.
- **CORE-18 and the gate of M8.** Add a third way to fix the build a
  deployment serves: built in continuous integration and embedded in the
  server's binary.
- **Module 24, the agent harness.** State that the harness selects its
  client by the address it is given, and name the settings of a run.
- **C.16.** Add the harness's ordinary run on a row session to its goal, and
  its tests to the package's test task.
- **M12.** Extend the renames at the cutover past the command's name to
  `bin/cf-row`, `CF_ROW_*`, `~/.cf-row/`, the `/row/` routes, and
  `patterns-row/`.
- **Module 11's open question on the server as a new process.** It calls
  D15 proposed, and D15 is ruled.
