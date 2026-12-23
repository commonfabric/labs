# Repository Guidelines for AI Agents

Common Fabric compiles patterns into plans. The engine executes them over
labeled rows, and clients subscribe to projections of those rows. Start with
`docs/specs/compiled-row-runtime/README.md` for the contracts. The Rust agent
harness lives in `runtime/core/harness/`.

## Pace Layers

This repository contains many packages that compose and stack to create the
Common Fabric product. Each package is a directory inside `base/` or `runtime/`,
or is one of the two top-level directories `dashboard/` and `patterns/`.
`LAYOUT.md` says what each of these holds. `tasks/package-layout.ts` encodes the
same rule for the repository's tools.

These places are layers, and dependencies run between them in one order:
`base/`, then `runtime/`, then `dashboard/` and `patterns/` together. A package
imports from packages in its own layer or an earlier one. Inside `patterns/`,
the categories are ordered the same way: `system`, `product`, `apps`,
`examples`, `showcase`, `dev`. A pattern imports from its own category or an
earlier one. `deno task check-dependency-direction` fails on a production import
that runs against either order, and `deno task check-package-cycles` fails when
two packages import each other.

Inside `runtime/`, `core/` holds the Rust engine, server and CLI. Use `bin/cf`
to start a deployment or test entries in `patterns/`. The browser shell in
`runtime/shell/` uses `runtime/lib-shell/` and `runtime/ui/`. It builds URLs in
`runtime/shell/src/row/location.ts` with `rowPath()` from the client. The shell
and `runtime/fuse/` use `runtime/client/` for row sessions. Patterns construct
views. The client renders their templates through handles and services. Use
`runtime/state-inspector/` for state inspection and `runtime/harness-console/`
for agent runs.

## Documentation Lifecycle

Before writing or editing documentation, read [docs/README.md](docs/README.md),
which governs everything this repository writes down: how to write a document,
where a new one belongs, which examples belong in one, and how a document moves
to `docs/history/`. The rules that bite most often:

- **Live** documentation (everything outside `docs/history/`) describes the
  current system or pending plans. If your change alters behavior that a live
  document describes, update that document in the same change. Live
  documentation is forward-looking: it does not refer to previous states of the
  repository or justify decisions based on past choices. When a live plan
  reaches "done" or is abandoned, archive it.
- **Historical** documentation (`docs/history/`) holds point-in-time records.
  Never edit their content, and never treat them as descriptions of the current
  system. A new one gets the metadata header from `docs/history/README.md` and a
  single-line entry in `docs/history/INDEX.md`.
- TypeScript and TSX code blocks under `docs/` are type-checked in CI by
  `deno task check-docs`. A block selects the scaffold it compiles inside with
  an opening context comment; `docs/check.md` defines that vocabulary, which is
  not derivable from the source.
- The words themselves — American spelling, and one word per concept — are
  standardized under "Word choice" in `docs/development/DEVELOPMENT.md`, and
  that reaches comments, error and log messages, and test descriptions too.

## Engineering principles and coding style

Every security problem is in scope, whether you are writing or reviewing. Fix
it, or file it as an open problem if the change at hand cannot fix it. A
document, comment, or historical record that says a weakness is accepted,
deliberate, or out of scope is not a reason to leave it.

### Spaces and servers are not security boundaries

Labels protect data, and a value keeps its label wherever it goes. Spaces and
servers only decide where data is stored and who runs the code. Whatever works
between two instances in one space therefore works across spaces and servers,
under the same label and role checks. A crossing needs infrastructure that
passes things around, and nothing else.

Before you add a refusal or a check to protect something that crosses a space or
a server, ask whether you would add it between two instances in one space. If
not, leave it out. Limits that keep the infrastructure working, such as those on
hops, retries and message sizes, are not meant here. These are the usual reasons
for adding a protection, and why they do not hold:

- **"The value leaves its space, so people there could read it."** Sending a
  value does not disclose it. Its label travels with it, and the other space
  shows it only to people whom the label allows.
- **"The other space might not respect the label."** The runtime relies on every
  server that holds data to apply the label rules. Authentication shows which
  server it is, not that it does so. Whether to trust a server is a question
  about the whole server, and a check on one operation does not answer it.
- **"The receiving field declares no label for this."** The field accepts or
  refuses the value by the rule that applies inside one space.
- **"That the call happened at all reveals something."** What decided about a
  call adds its label to what the call writes. That is no reason to stop it.
- **"The author of the view could misuse the person's access."** The other space
  checks the role of the person who acts, as for a call that they make there
  directly. The view's author gains nothing.
- **"Refusing is the safe choice for now."** A refusal protects nothing that the
  label does not protect already. It breaks a feature, and later work builds on
  it as if it were a rule.

If you find a leak that these answers do not cover, it exists inside one space
too. Fix the label rule, so that the fix applies everywhere. If infrastructure
is missing, build it, or report the operation as not supported yet. Do not call
that a policy, and do not write it into a specification as a rule.

### Writing Code

Before writing or changing code anywhere in this tree, read
`docs/development/DEVELOPMENT.md` and `docs/development/code-comment-style.md`.
That obligation does not depend on which part of the tree you are working in, on
how small the change is, or on whether you would call the work "development".
`DEVELOPMENT.md` holds the coding style and the engineering principles.

The `writing-code` skill at `skills/writing-code/SKILL.md` is the map: which
document governs the thing you are about to touch, what to run before pushing,
and — the part a green run tells you nothing about — the conventions no gate
enforces, which are therefore left to a reviewer to find by reading. `skills/`
is the canonical authored source; Codex discovers the repo-local mirror through
`.agents/skills/`, and Claude through `.claude/skills/`.

### Reviewing Code

Reviewing a changeset — including reviewing your own before you push — goes
through the `cf-review` skill at `skills/cf-review/SKILL.md`. A general-purpose
review command supplied by your agent harness knows nothing about this
repository and is not a substitute for it.
`docs/development/pr-review-comments.md` covers reading and answering the review
comments a pull request collects.

### Running the CLI

The Rust CLI in `runtime/core/cf/` runs through `bin/cf`, which
`deno task install-cf` puts on PATH once per machine, and `skills/cf/SKILL.md`
covers invoking it. `deno task cf …` runs the same CLI from any directory inside
the checkout and needs nothing on PATH, so use it in a shell where `cf` is not
found. Only `bin/cf` handles `cf which`, which reports the checkout a `cf` would
run.

### Test-reporting key

If `CF_TEST_RECORDS_KEY_FILE` is unset and no reporting key is installed
(`test-records-key.json` in `$XDG_CONFIG_HOME/commonfabric/`, or in
`~/.config/commonfabric/` when that variable is unset), or the variable names a
file that does not exist, mention once per session, as a friendly suggestion,
that `deno task test-records-key setup` is worth running once your user
contributes regularly (`docs/development/test-records.md`, "Getting a key").

### Pattern Development

The compiled patterns live in `patterns/`. Keep `patterns-legacy/` read-only as
a porting reference. If you are developing patterns, use the `pattern-dev` skill
at `skills/pattern-dev/SKILL.md`. `docs/common/README.md` indexes the pattern
documentation. When authoring or reviewing a skill itself, read
`docs/development/skill-authoring.md` and `docs/development/skill-audit.md`. For
reading or changing Topics on Watershed, use `skills/topics/SKILL.md`.

### Runtime Development

If you are developing runtime code, start with:

- `docs/development/LOCAL_DEV_SERVERS.md` - **CRITICAL**: How to start local dev
  servers correctly (use `bin/cf dev`)
- `docs/development/TESTING.md` - Running the test suites, and the hub that
  links the other testing docs
- `docs/development/unit-test-coding-style.md` - How a unit test file is shaped.
  Read it before writing a new test file; not every file in the tree follows it,
  so a neighbor is not evidence of it
- `docs/development/COVERAGE.md` - The coverage mechanisms, and the measured-set
  gate, the only coverage check that fails a pull request
- `docs/development/debugging/` - Runtime errors, type errors, and
  troubleshooting
- `docs/development/DEPENDENCIES.md` - Adding and rolling dependencies

Contextual Flow Control (CFC) is specified outside this repository, in
`commonfabric/specs` under `cfc/`, as prose with pseudocode, a Lean development,
and a paper that are kept equivalent, and the runtime here is held to that
specification. A change that alters what CFC decides goes through the
specification first, proof included; code may land ahead of a ruling only under
a budgeted `SPEC-PENDING` marker. `docs/development/cfc-spec-correspondence.md`
is the procedure: how to classify a change as host arrangement, conforming
implementation, or semantic gap, how a gap is filed as a specs pull request, and
what to do without access to the private specs repository. It governs the Rust
kernel and its callers in `runtime/core/`, the language tests in
`base/pattern-language/test/`, the client in `runtime/client/src/`, the browsing
companion in `runtime/agent-browsing/src/`, the Rust harness sources and tests
under `runtime/core/harness/` (including `loop/src/labels.rs`,
`sandbox/src/cfc.rs`, the Fabric provider and the export audit), and every
`docs/specs/cfc-*.md`; the harness audit's clause derivation is
`docs/specs/agent-harness/04-cfc-spec-correspondence.md`.

`docs/README.md` maps the whole documentation tree, `docs/development/README.md`
indexes the rest of the development documentation (configuration, benchmarks,
deploying, the continuous-integration policies), and `docs/features/README.md`
indexes one document per feature or aspect of the runtime. Read the relevant one
before you change a subsystem you have not worked on before. Three obligations
are easy to miss:

- `docs/development/EXPERIMENTAL_OPTIONS.md` is the central registry of every
  experimental flag. Read it before adding, changing, or removing a flag, and
  update it in the same change.
- `docs/development/space-clone-rehearsal.md` is the procedure for rehearsing a
  pattern update against a writable copy of a real space. Read it before any
  pattern update against a space that holds real data.
- A new workspace package is three edits: its path in the root `deno.jsonc`
  `"workspace"` array, a `"tasks"` object with a `"test"` entry in its own
  `deno.jsonc` (without it the root test runner refuses to start), and a checked
  path in `tasks/typecheck.ts`. `.claude/rules/workspace-packages.md` has the
  detail.

#### Browser tests in agent sandboxes

On macOS, a command that can launch a browser needs unsandboxed execution. Your
harness reports whether your session is sandboxed: if it is, request unsandboxed
execution rather than trying the command there first. The browser-launching
commands are the root `deno task test`; the unfiltered root
`deno task integration`; unfiltered integration runs for `shell` and `client`;
`deno task test-gap` when what it chose includes browser tests; `deno-web-test`;
and focused or filtered tests whose setup launches Chrome through Astral or
`ShellIntegration`. Deno's `-A` flag does not escape the outer sandbox, and a
browser startup failure caused by that sandbox is not test evidence. The
complete rule is in
[`docs/development/TESTING.md`](docs/development/TESTING.md#browser-tests-in-agent-sandboxes).

#### Starting Chrome without the launcher

A script that runs the Chrome binary itself, rather than through Astral or the
integration browser launcher, passes `--use-mock-keychain` and
`--password-store=basic`. Without `--use-mock-keychain`, Chrome on macOS can
show the developer a keychain password dialog
([details](docs/development/TESTING.md#starting-chrome-without-the-launcher)).

## Instructions for committing to this repository

Before committing, squashing, or otherwise getting a branch ready to be reviewed
or landed: Execute repo-wide `deno fmt --check`, `deno lint` and
`deno task check`, and run all relevant tests. A pull request's continuous
integration runs only part of the suite. `deno task test-gap` runs, within a
ten-minute budget, the tests the change reaches through its imports that the
pull request will not run; prefer it to choosing tests by hand
(`docs/development/TESTING.md`, "Running what a pull request leaves out"). The
type check is its own step: a package's `test` task runs its tests, and whatever
those happen to type-check on the way is no substitute for checking the
workspace. In `patterns/` the workspace check covers browser modules and shared
contracts. Run `deno task check-row-patterns` to compile the patterns and their
tests with Rust, verify plans and check locks. Run `bin/cf test patterns/` to
execute the tests.

A pull request's `ci:` label changes how much its continuous integration runs
([details](docs/development/test-selection.md#how-continuous-integration-runs-the-lanes)).
With no label, a run takes eight or more lanes of five minutes each. Use at most
one `ci:` label; a misspelled one fails the run. Changing any label starts a new
run.

- `ci: full` runs every test, as `main` does: around sixty lanes of half an hour
  each, roughly fifty times the runner time of an unlabelled run
  (`deno task ci lane --lane-count --full` prints the count). It runs up to
  forty lanes at once on the organization's sixty shared runners, keeping them
  busy for an hour or more and delaying every other pull request. Use it only
  when a change can break tests far from the files it edits (the runtime's core,
  the test harness, the CI workflow, a dependency upgrade) and
  `deno task test-gap` cannot cover that reach. Never use it on a change that
  fixes a flaky test: under this label, flaky tests do not fail the pull
  request.
- `ci: <n>x`, such as `ci: 2x`, multiplies by n the time spent on the extra
  tests a pull request runs beyond those its change makes mandatory. Use
  `ci: 2x` or `ci: 3x` for a risky change that does not need everything; past
  about `ci: 4x` the thirty-lane cap stops a larger n from running more.
  `ci: 0x` runs only the mandatory tests; use it for a change to documentation
  alone.

To wait on GitHub (checks finishing, a pull request merging, a workflow run
ending, or a review arriving), do not run `gh` in a loop. Wait through the
organization's GitHub webhook relay, as
[`github-webhook-relay/agent-instructions.md`](https://github.com/commonfabric/infra/blob/main/github-webhook-relay/agent-instructions.md)
in `commonfabric/infra` says. That directory's README says how to add this to
your own agent's instructions, so that it holds in every repository.

When babysitting a PR through CI, look for review comments in addition to failed
CI jobs. Cubic reviews nearly every PR here, and its review lands a few minutes
after each push, so wait for it before concluding a PR has none. Read its
findings with `gh api --paginate repos/commonfabric/labs/pulls/<n>/comments`;
they are inline review comments, which `gh pr view` does not return.
`docs/development/pr-review-comments.md` covers the rest. When facing
difficulties getting coverage checks to pass, consider the information in
`docs/development/COVERAGE.md`.

### Fixing a flaky test

The dashboard serves the tests that are flaky, with the runs in which each one
failed, at `/labs/test-selection/flaky.json` on
`https://dashboard.<tailnet>.ts.net`, and cfs' at
`/cfs/test-selection/flaky.json`. Skip a test whose `fix.status` is `tentative`,
since its fix has already merged. After your own fix merges, mark the test as
fixed by a `PUT` to `/labs/test-selection/flaky/fixes`, or to
`/cfs/test-selection/flaky/fixes` for a cfs test, or the dashboard goes on
asking for a fix. `docs/development/TESTING.md`, "Fixing a flaky test", has the
detail.

### Automated gates

Each of these `deno task` gates fails CI on its own, and none of them runs as
part of `deno task check`.
[`docs/development/automated-gates.md`](docs/development/automated-gates.md)
says what each one catches and how `tasks/typecheck.ts` records the trees it
leaves out; read it when one fails, or before adding a check exemption.

- `check-no-waitfor` — an integration test that imports the polling `waitFor`
- `check-bench-workflow` — a benchmark the dashboard names that CI no longer
  runs
- `check-docs` — a TypeScript block under `docs/` that stopped compiling
- `check-docs-history-index` — a malformed or missing `docs/history/INDEX.md`
  entry
- `check-conflict-markers` — an unresolved merge-conflict marker
- `check-control-characters` — a literal control codepoint in tracked source
- `check-test-shuffle` — a test runner started without a shuffle seed
- `check-skill-facts` — a path or import cited by a skill, an `AGENTS.md`, a
  rule, or a hook script that stopped resolving
- `check-address-examples` — a written cell address the reference parser refuses
- `check-cfc-correspondence` — the runtime's CFC claims against the committed
  specification snapshot
- `check-single-copy-deps`, `check-unused-deps`, `check-deno-pins` — dependency
  declarations
- `check-deno-tls` — a Deno whose TLS clients do not offer the post-quantum key
  exchange X25519MLKEM768 first, with their first key share for it
- `check-package-cycles` — two packages that import each other
- `check-dependency-direction` — a production import from a package to a later
  layer, or from a pattern to a later category
- `check-completion-slots` — a `cf` option or positional nobody decided about
  completing
- `check-command-docs` — a public `cf` command missing help or a manual entry
- `check-test-topology` — test surfaces the lanes fail to account for
- `check-action-pins` — action revisions that disagree with their release tags
- `check-host-boundary` — application logic inside compiled row hosts
- `check-ruling-markers` — invalid compiled row ruling markers
- `check-key-creation` — an Ed25519 or P-256 key made in production code
- `check-test-aliases` — a test-identity alias line edited, removed, duplicated,
  or cyclic
- `check-iframe-bundles` — an iframe pattern's committed `guest.js` that differs
  from what its guest source builds; `deno task bundle-iframe-guests` rebuilds
  them

The detail behind each gate also lives in `.claude/rules/`, one file per kind of
file it governs. Claude Code loads the matching rule on its own when it reads a
file the rule names; an agent without that mechanism reads the rules directly,
and `.claude/rules/README.md` says which covers what.
