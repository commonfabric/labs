---
status: historical
created: 2026-12-13
archived: 2026-12-13
reason: "Record of 2026-12-13 of what the compiled row runtime implementation (branch compiled-row/v2 at 6c1768275b) builds and what ran when its server, command line, browser assets, and agent harness adapter were started by hand; kept as the evidence for the launch path proposal."
---

# Launching the compiled row runtime: what the implementation had, and what ran

Subject: branch `compiled-row/v2` at commit `6c1768275b`, the head of pull
request #10529 when it was fetched on 2026-12-13, checked out detached in a
worktree. Nothing in the repository was changed. Every server started by
hand listened on port 8190 or 8191. The demo server and the tests each
started a private server of their own on a port they chose. Every process
that was started was stopped by its process identifier or ended with the
program that started it.

Machine: macOS, cargo 1.93.0, Deno 2.9.8. `wasm-opt`, `wasm-pack`, and
`wasm-bindgen` were not installed.

In the commands below, `$S` is a scratch directory outside the repository
and `$B` is `runtime/core/target/debug`.

A step this record does not say ran did not run.
["Not run"](#not-run) lists the paths that were left out.

The proposal this record supports is
[the launch path proposal](../../../plans/compiled-row-runtime/launch-path.md).

## Programs the Cargo workspace builds

`runtime/core/Cargo.toml` has 17 members. Six produce executables:

| Binary | Crate | What it is |
| --- | --- | --- |
| `commonfabric-row-server` | `server` | The server host. `Usage: commonfabric-row-server [--compile-mode isolated\|in-process] [--dev-origin ORIGIN]... CONFIG.json` |
| `cf-row` | `cf-row` | The command line. Rust, clap, 41 subcommands. A row client plus `cf-row test`. It has no subcommand that starts a server. |
| `commonfabric-compiler` | `compiler` | Three modes in one `main`. With no `--` argument it is the framed compile worker the server starts: it reads one request on standard input and writes one reply on standard output, and it enters confinement first. `--compile ENTRY --out-dir DIR` compiles local files. `--print-table` prints the language table. |
| `compiled-row-abi` | `abi` | Tooling for the binary interface, behind the feature `tooling`. |
| `commonfabric-core-floors` | `floors` | Floor measurements. |
| `record-plan` | `workloads` | Workload tooling. |

The WebAssembly core is the `wasm` crate built as a `cdylib` with plain
exports. It uses neither `wasm-bindgen` nor `wasm-pack`.

This build worked, in 1 min 01 s for a debug build:

```sh
cd runtime/core
cargo build --locked -p commonfabric-core-server \
  -p commonfabric-core-cf-row -p commonfabric-core-compiler
```

Debug sizes: `cf-row` 92 MB, `commonfabric-row-server` 115 MB,
`commonfabric-compiler` 38 MB. `otool -L` on `cf-row` lists `libiconv` and
`libSystem` only. SQLite is compiled in.

## Server configuration

Read from `runtime/core/server/src/main.rs` and
`runtime/core/server/README.md`.

- One positional JSON file. Unknown fields are rejected. The fields are
  `listen` (default `127.0.0.1:8090`), `static_dir` (required), `data_dir`
  (required), `server` (an optional deployment identifier to check),
  `max_sessions`, `lifetime_ms`, `represents_ms`, `acts_for_ms`,
  `reads_for_ms`, `dev_origins`, `compile`, and `features`.
- Environment: `CF_ROW_SIGNING_SEED_FILE`, required, names a file of exactly
  32 raw bytes outside `static_dir`. `CF_ROW_AUTHORITY` is the authority
  behind a reverse proxy. No other setting has an override from the
  environment.
- On disk: `data_dir/creation.json` must exist. It holds
  `{"creators": {DID: limit}, ...}`. A principal that is absent from the map
  cannot create a space, and the map has no entry that stands for every
  principal. The server creates `data_dir/spaces/{data,records,restore}` and
  one `space.sqlite` per space. `static_dir` must exist.
- Signals: SIGINT and SIGTERM stop the server. SIGHUP reloads the feature
  lists and nothing else.
- Compile: `isolated` is the default mode. The server looks for
  `commonfabric-compiler` beside its own executable
  (`current_exe().with_file_name("commonfabric-compiler")`), or at
  `compile.executable`.
- Routes: `/ws` with the subprotocol `cf-row-v1`,
  `/spaces/{space}/api/bootstrap`, `/health`, `/.well-known/cf-server`,
  `/api/compile`, `/build-manifest.json`, `/assets/{*path}`, and a fallback
  that serves a file of `static_dir` from disk.

## Command line configuration

`--server` or `CF_ROW_SERVER` (a `ws://` or `wss://` origin), `--key` or
`CF_ROW_KEY_FILE` (32 raw bytes or 64 hexadecimal digits), `CF_ROW_SEED` (the
seed as hexadecimal digits), `--deployment` or `CF_ROW_DEPLOYMENT`,
`--journal-dir` or `CF_ROW_JOURNAL` (default `$HOME/.cf-row/journal`),
`--delegation`, `--scope`, `--branch`, `--event-id`, and `--confirm-stdin`.

`docs/development/cf-row.md` in the pull request documents the command line.
Its example uses port 8080. The server's default and the server's README use
8090.

## Starting the server and using the command line

Ran, and worked:

```sh
mkdir -p $S/run1/{public,data,keys} && cd $S/run1
$B/cf-row keygen keys/owner.key            # prints the principal identifier
head -c 32 /dev/urandom > keys/deployment.seed
echo '{ "listen": "127.0.0.1:8190", "static_dir": "public", "data_dir": "data" }' \
  > server.json
echo '{ "creators": { "<owner DID>": 8 }, "invitation_lifetime_ms": 60000 }' \
  > data/creation.json
CF_ROW_SIGNING_SEED_FILE=keys/deployment.seed \
  $B/commonfabric-row-server server.json
# standard error: Compiled-row server listening on 127.0.0.1:8190
```

- `GET /health` returned `{"status":"ready"}`.
- `GET /.well-known/cf-server` returned the signed description with
  `"builds":[]` and `"serverBuild":"0.0.0"`.
- `GET /` returned 404 with an empty `public/`.
- `cf-row create --home` and `cf-row create` committed.
- `cf-row check` and `cf-row save --first` of
  `base/pattern-language/survey/lunch-poll/main.tsx` worked, through the
  isolated compiler child.
- A four-line list pattern, the one in `runtime/core/cf-row/tests/directory.rs`,
  worked through `save`, `instantiate`, `describe`, `call .../add`, and
  `read .../count`. The count read back as 1.
- `cf-row save` prints the lock file's text in its output. It writes no lock
  file.

## Installing a root pattern in a home space

The genesis has to name the root lineage, and the lineage is known only after
a compile. This sequence worked for the four-line list pattern:

```sh
$B/commonfabric-compiler --compile pat/main.tsx --out-dir out1
L=$(jq -r .lineage out1/root.lock)
home=$($B/cf-row create --home --root $L | jq -r .address)
$B/cf-row save "$home" pat/main.tsx --first --lock out1/root.lock
$B/cf-row instantiate "$home" $L --root
$B/cf-row resolve "$home/~root"            # found, kind instance
```

What failed on the way:

- `instantiate --root` in a space created without `--root LINEAGE` was
  refused with the class `guard`, exit status 26.
- `cf-row save` and `cf-row check` of `patterns-row/system/home/main.tsx` and
  of `patterns-row/system/fabrichat/main.tsx` returned `{"status":"refused"}`
  with no class and no diagnostic. This held in a home space and in a regular
  space, and in both the `isolated` and the `in-process` compile mode. The
  local `commonfabric-compiler --compile` accepts the same Home source.
  `apps/topics/ui.tsx`, `apps/shared-note/main.tsx`, and
  `system/home-protocols/main.tsx` check without error. The cause was not
  found.
- `instantiate` of the lunch poll with no bindings was rejected with the
  class `invalid`, exit status 4.

## The browser side as built

- WebAssembly: `bash runtime/core/wasm/build-browser.sh OUT.wasm` ran and
  worked in 21 s. It is `cargo rustc` for `wasm32-unknown-unknown` in its own
  target directory, then `wasm-opt` if it is installed, then
  `python3 wasm/layout.py`. Without `wasm-opt` the result was 1,100,404 bytes
  raw and 394,522 bytes compressed with gzip. The ceiling in continuous
  integration is 250,000 bytes compressed, and continuous integration
  installs Binaryen 132 through npm to reach it.
- JavaScript: every browser file starts as TypeScript. The bundler in
  `runtime/row-client` is
  `deno bundle --minify --sourcemap=inline --platform browser`
  (`src/boot/assets.ts`). Deno prints that `deno bundle` is experimental. The
  existing shell in `runtime/shell` is built by `felt`, which runs esbuild
  from Deno. The pull request adds `src/row/entry.ts` to it as a second
  entry, `scripts/row.js`, and `public/index.html` loads that entry for paths
  under `/row/`.
- Bundles made with `deno bundle`, each in under 1 s:
  - `runtime/shell/src/row/entry.ts`: 96 modules, 190 KB. Its sources are
    the row client, the shell, `lib-shell`, base packages,
    `@noble/post-quantum`, `@noble/hashes`, `multiformats`, and `hash-wasm`.
    It holds no Lit and nothing from `runtime/ui`.
  - `runtime/row-client/src/boot/main.ts`, the demo page: 445 modules,
    438 KB. It adds 35 source files of `runtime/ui`, `lit`, `lit-html`,
    `@lit/reactive-element`, `@lit/context`, and `marked`.
  - `runtime/row-client/src/worker/core-worker.ts`: 4 modules, 6.5 KB.
- Build manifest: written by TypeScript only
  (`runtime/row-client/src/boot/manifest.ts`) and verified by the Rust
  server. It lists exactly four files in this order:
  `commonfabric_core_wasm.wasm`, `index.html`, `main.js`, `worker.js`, each
  at `/assets/<sha256>/<name>`. It also holds `formats` and `profiles`, which
  are constants in the TypeScript file. The server reads builds when it
  starts and at no other time.

## Serving the shell from the Rust server alone

Ran, and worked. `public/` was assembled by hand:

- `index.html`, with a `<meta name="server">` that holds the deployment
  identifier and an inline module that imports `/main.js` and calls
  `startRowShell`
- `main.js`, the bundle of `runtime/shell/src/row/entry.ts`
- `worker.js` and the WebAssembly file
- a manifest written by a 20-line Python script that reproduces
  `buildManifest`

After a restart of the server:

- `/.well-known/cf-server` listed the build with its identifier, formats,
  profiles, and manifest path.
- `/`, `/main.js`, `/worker.js`, the `.wasm` file, and
  `/build-manifest.json` returned 200.
- `/row/<anything>` returned 404. The server has no fallback to `index.html`.
  A symbolic link from the decoded route path to `index.html` makes the route
  work, which is what `runtime/shell/test/row-shell-browser.test.ts` does.
- `main.js` came back uncompressed to a request with
  `accept-encoding: gzip, br`.
- A browser showed the dialog "Sign in on this device. Choose your identity
  key file."
- Headless Chrome through Playwright, given `keys/owner.key` as the file:
  the page linked a device key, opened the socket, and drew Space, Members,
  History, and Inspector, "My Spaces", a "Create a space" button, and the
  inspector's list of the root instance's exports (`output · count`,
  `verb · add`). It also showed "Error: Missing directory view pendingRuns",
  because the root was the list pattern and not Home, and "Device linked.
  Recording the delegation is pending."
- The page requested `main.js` and `/.well-known/cf-server` and nothing else.
  It loaded neither `worker.js` nor the WebAssembly core. The shell entry at
  this commit draws its own panels and does not render a pattern's `[UI]`.

No Deno process ran while the browser used the page. Deno ran once, to
bundle.

## The pull request's own browser paths

- `deno test -A --no-check runtime/shell/test/row-shell-browser.test.ts`,
  outside the sandbox: failed twice at line 175. The page loaded from the
  native server with status 200 and showed the Join button. After the click
  the page said "Invitation unavailable" where the test expects "Joined".
  The cause was not looked for.
- `deno run -A runtime/row-client/scripts/build-browser.ts
  base/pattern-language/survey/lunch-poll/main.tsx $S/demo-lunch
  --compiler=rust --bootstrap runtime/row-client/demo/lunch-poll.json
  --cache-assets` worked in 25 s. It wrote `server.json`, `demo.json`,
  `instance.plan`, `instance.lock`, `manifest.json`, and `public/`.
- `deno run -A runtime/row-client/demo/serve.ts --cache-assets
  $S/demo-lunch/server-8191.json` worked. It is a Deno HTTP server that
  starts a private `commonfabric-row-server` child on a random port, renders
  the first screen on the server, relays the socket, and offers development
  signers through `?viewer=N`. A browser showed the lunch poll, and a click
  on "Join poll" updated the page. `curl` without a browser's headers got
  403.

## The agent harness

The pull request adds `runtime/cf-harness/src/row-adapter/` and changes
`src/main.ts` so that `--backend row <run.json>` as the only three arguments
runs `runRowHarness`. Every other argument list goes to the existing command
line unchanged.

Read from the tree:

- `runRowHarness` reads one JSON file: a target `address`, the deployment
  identifier as `server`, the agent's `seedFile`, the `acts-for` `chain` as
  hexadecimal strings in issuer order, a `readBound`, a `proposalDirectory`,
  and a list of `operations`. It runs the operations in order and prints one
  JSON line for each. It starts no model, no provider, and no sandbox.
- Outside tests, `connectRowAdapter` has one caller, `runRowHarness`. The
  harness's ordinary run, which holds the model loop, has no path to it.
  `live-delegation.test.ts` connects a `CfHarnessPromptLoop` to the adapter
  inside a test.
- The existing run reaches the runtime being replaced through
  `--fabric-api-url`, `--fabric-identity` (a PKCS#8 key file), and
  `--fabric-space` (a name or a `did:key`), which go together, with defaults
  from `CF_HARNESS_FABRIC_API_URL`, `CF_HARNESS_FABRIC_IDENTITY`, and
  `CF_HARNESS_FABRIC_SPACE`. `--max-confidentiality` is the run's read
  ceiling.
- The package's `deno-test` task names the directories `test` and
  `audit/test`. The adapter's four test files are under `src/row-adapter/`.
  No workflow file names them.
- `runtime/cli/lib/row/operations.ts` imports the adapter's `handles.ts`.

Ran, against a server on port 8190 with a space that held one instance of the
four-line list pattern:

```sh
$B/cf-row keygen keys/agent.key
$B/cf-row delegation issue "$home" "$agent_did" --acts-for \
  --expires "$in_one_hour_ms" --out keys/agent.link
# run.json holds the instance address, the deployment identifier, the path
# of keys/agent.key, the hexadecimal text of keys/agent.link, an empty read
# bound, a proposal directory, and three operations.
cd runtime/cf-harness && deno task run --backend row $S/run4/run.json
```

- `delegation issue` wrote the link and the home space recorded it.
- `discover` printed two tools built from the instance's interface: `count`
  with the class `read` and `add` with the class `write`.
- `call` of `add` committed once the argument was named `0`. The interface
  names the verb's one argument `0`, and a call that named it `title`, as the
  handler's source does, failed in the harness with "Missing tool argument".
- `read` of `count` returned 1, and a read by the owner through `cf-row`
  agreed.
- The run took under one second.

`deno test -A --no-check runtime/cf-harness/src/row-adapter/` ran all four
files. `delegation.test.ts` and `tools.test.ts` passed. `adapter.test.ts`
failed in 1 step and `live-delegation.test.ts` in 7, and 13 steps passed in
all. Each failing step starts a server with a configuration that holds a
`principals` field, and the server exits with "unknown field `principals`".

## Timing that bears on a wrapper

`cargo run -q --locked -p commonfabric-core-cf-row -- identity` with nothing
to rebuild took 1.2 to 1.5 s of elapsed time in three runs. The built binary
took 0.016 s.

## Read from the tree and not run

- Decorators: of the 14 components the row page registers in
  `runtime/ui/src/v2/row-components.ts`, at least `cf-button`, `cf-input`,
  `cf-select`, `cf-textarea`, and `cf-markdown` use standard decorators with
  `accessor` fields. A bundler for the component library has to lower
  standard decorators. Whether the version of oxc the workspace depends on
  does so was not checked.
- A second command line for this runtime exists inside the command line of
  the runtime being replaced: `runtime/cli/commands/row.ts` and
  `runtime/cli/lib/row/` add a `cf row` command group in TypeScript, about
  2,700 lines, which repeats part of `cf-row`.
- `runtime/shell/test/row-entry.test.ts` serves the shell's `index.html` and
  `scripts/row.js` from the Rust server's `static_dir`.
  `runtime/shell/test/row-shell-page.ts` is the only page that connects the
  shell's session to `RowClientHost`, the worker, and the WebAssembly core,
  and it is a test page.
- `runtime/row-client/demo/serve.ts` renders the first screen on the server
  by running the WebAssembly core and happy-dom inside Deno, holds the
  development signers' seeds, and relays the socket. The static
  `public/index.html` that `build-browser.ts` writes starts
  `demo/native.ts`, which expects a private seed in
  `sessionStorage["row-fixture"]` that only tests put there.
- `runtime/transition/src/native.ts` writes a `server.json` with
  `principals`, `spaces`, and `plans_dir` and no `data_dir`. The server
  rejects unknown fields and requires `data_dir`.
- `.github/workflows/compiled-row-core.yml` runs cargo's formatter, clippy,
  and tests for native code and WebAssembly, the size check with Binaryen 132
  from npm, and two Deno checks. No job starts the server with browser
  assets, and none builds the browser JavaScript. Node runs the WebAssembly
  tests through `run-wasm-tests.mjs`.
- The deployment of the runtime being replaced, from
  `docs/development/deploying.md` and `tasks/build-binaries.ts`: continuous
  integration builds a `toolshed` binary with `deno compile --include`, which
  embeds the shell's `dist` directory, and the bastion scripts install that
  binary. The binary serves the shell from its own origin.
- The new server has no root task, no wrapper under `bin/`, and no entry in
  `ports.json`. The pull request adds three root tasks, all of them checks:
  `check-ruling-markers`, `check-host-boundary`, and `check-row-patterns`.

## Not run

- `deno task build` in `runtime/shell`, the `felt` build
- the FabriChat and Home demo launchers and the script that drives two
  browsers
- `cargo test --workspace`
- a release build, and a container build
- the harness's model loop against a row server, which has no entry point
- a bundle of the browser assets by any tool other than Deno

## Later commits

By the end of the day the pull request's head was `c52f3fbaa3`, four commits
later. They add publishing and following commands to `cf-row` and change the
directory's storage. A diff of `runtime/core/cf-row/src/args.rs`,
`runtime/core/server/src/main.rs`, `runtime/core/server/src/http.rs`,
`runtime/shell`, `runtime/row-client/src/boot`, and `runtime/cf-harness`
between the two commits shows no server entry point in `cf-row`, no change to
how assets are served, and no change to the harness. Nothing was built or run
at the later commit.
