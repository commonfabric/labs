## Testing

### Running Tests

Choose the suite by what the change exercises. Run from the checkout root.

| Surface | Command |
| --- | --- |
| Workspace types, including iframe guests and shared contracts | `deno task check` |
| Workspace package tests | `deno task test` |
| One Deno package | `(cd runtime/navigation && deno task test)` |
| Rust engine, server, CLI and harness | `(cd runtime/core && cargo test --locked --workspace)` |
| Native compilation of patterns and tests, plan verification and locks | `deno task check-row-patterns` |
| What a compiler change does to the plans of unchanged patterns | `deno task compare-row-plans` |
| Whether a server can update its own Home, Proposals and Profile patterns | `deno task check-system-patterns` |
| Authored scenarios | `bin/cf test patterns/` |
| Whether the browser shows the right result of a press before the answer | `(cd runtime/core && cargo test --locked --workspace --test paired-run)` |
| Browser and deployment integration | `deno task integration` |

A focused Rust run selects the whole workspace and names its targets, as in
`(cd runtime/core && cargo test --locked --workspace --test space_admin_wire)`;
"Choosing what Cargo builds" in `runtime/core/README.md` says why.

Run the workspace type check separately. Package tasks can pass
`--no-check` to Deno. For a focused pattern run, pass its directory to
`bin/cf test`. [Pattern tests](pattern-tests.md) explains actor steps,
refusals and reproducing a failure.

### What a run ends with

The root `deno task test`, `deno task integration`, a `deno task test-gap` that
runs tests, and every continuous-integration lane end with a block headed `test summary`, built
by `base/ci/src/test-summary.ts`. A passing run's block is one line of counts. A
failing run's block gives, for each of its first twenty failing tests, its name,
its file, a command that runs it again where its kind of test has one, and the
first lines of its error, and counts the rest. For a command that failed without
a failing test to explain it, the block quotes the end of that command's output.
The block ends with where the full logs are, so reading the end of the output is
enough to know what failed and what to run next.

The root `deno task test` writes each package's output to a log file rather
than to the console. A failing run keeps the directory of logs and names it in
the block; a passing run deletes it. A lane also writes the block into the
job's step summary, and raises an error annotation for each of its first ten
failing tests, which the pull request's checks and `gh run view` show.

### Running one test by name

Use `--filter` on a package's `test` task, not on the root one. The root task
runs `tasks/workspace-tests.ts`, which takes no arguments and refuses a run
given any.

```bash
cd runtime/navigation
deno task test --filter "test name"
```

`deno test --filter` compares the pattern with the names of top-level tests
only. In a file written with `describe()` and `it()`, the top-level test is the
`describe()`, and each `it()` inside it runs as a step of that test. So the
pattern has to match the `describe()` name, and the whole block runs. A pattern
that matches only an `it()` description matches nothing, and the package's
`test` task then fails, saying the filter matched no test.

The flag is passed to the `deno test` that the package's own task invokes, so
the preloads, the permissions, and the file globs that package's tests need are
all still applied.

`deno task` appends the extra arguments to the end of the task's command line.
A package's `test` task runs `tasks/run-member-tests.ts`, which is handed the
names of the package's tasks that make up its tests — its `deno-test`, and any
others such as a browser half — and the order to run them in. That script gives
the appended arguments to `deno-test` and to nothing else, so a filter reaches
the tests:

```bash
deno task test --filter "test name"
```

The package's `test` task in its `deno.jsonc` names what it runs, and
`deno task <name>` runs any one of them on its own. `deno task test` also
prints each command line as it runs it, which shows where the flag was
appended.

A package can run a test runner of its own, as `dashboard` does through
`tasks/run-test-batches.ts`, and appended arguments reach whatever that runner
does with them, which its own source says.

A test's name is also its identity in the run-record store, so a renamed test
must be listed in `tasks/test-identity-aliases/` to keep its recorded
history joined to its new name.

### Running what a pull request leaves out

A pull request's continuous-integration run does not run every test. It runs
the test files the change edits, the tests that the topology declares it to
reach, such as the integration tests of most Rust crates, and a fixed budget of
others chosen by their history (`DISCRETIONARY_SECONDS`), as
[test selection](test-selection.md) describes. A test that imports a changed
module can therefore go unrun until the default branch runs everything. Before
opening a pull request, run those tests rather than tests the pull request will
run anyway:

```bash
deno task test-gap --dry-run   # what would run, and what it is projected to cost
deno task test-gap             # run it
```

It finds the test files the change reaches through their imports or through a
data file whose path the text literals in them or in a module they import spell
out, and the Rust test programs of a changed crate and of every crate that
depends on it, takes away every test the pull request's default selection runs,
and runs the rest, choosing them nearest the change first and passing over any
that would take the run past ten minutes of work as the selection's cost model
prices it. `--seconds` sets another budget, and `--base` the ref the change is
measured against. A run that runs tests ends with the block described in [What a
run ends with](#what-a-run-ends-with). After it come anything the run could not
clean up, the failing tests that pull requests hold back as too flaky, which do
not fail the run, and the test units left out by name, among them any this
machine lacks something for, with the commands that run the Rust ones. The last
line says how many units and tests neither the pull request nor the run covers,
except those that a stopped run did not get to: a warning reports that. Read
both before you write that every test the change reaches has passed, and say so
only of the ways of reaching that the section below names. A run that could
start none of the tests exits with 3, not with 0. [Running locally what
a pull request leaves
out](test-selection.md#running-locally-what-a-pull-request-leaves-out) has the
detail. A `ci:` label on the pull request makes continuous integration itself
run more or less; `AGENTS.md`, "Instructions for committing to this repository",
says when each is worth its cost.

### Every test has to pass on its own

A continuous-integration lane selects individual tests, not whole files. A lane
given one `it()` out of a file registers every other test in the file as
ignored. A `describe()` some of whose tests run still runs its `beforeAll` and
`afterAll` hooks, once, and a `describe()` none of whose tests run runs none of
them. `beforeEach` and `afterEach` run around each test that runs. So what a
test needs comes from a hook or from the test itself, and never from a test
above it. Arrange the starting state and navigation inside the
test. A shared `beforeAll` can start a browser, but
`ShellIntegration.bindLifecycle()` clears exceptions in `beforeEach`.
Open the page inside the test so its bootstrap failures reach `afterEach`.

To reproduce a lane that skips siblings, set `CF_TEST_ROOT` to the checkout
root and `CF_TEST_SKIP_LIST` to a JSON file mapping repository-relative
test paths to arrays of full test names. Join a describe chain with
` > `. A name matching a suite skips every test inside it. Check the
ignored count. [Waiting in tests](waiting-in-tests.md) explains why a
wait the starting state already satisfies proves nothing.

### Every test run shuffles its order

Every test run reorders the tests it runs, always, with no flag to remember.
A test that quietly needs another test to have run before it passes for as
long as nothing disturbs the order, and a runner left to itself walks its
tests in the order they were declared, so such a dependence is otherwise found
only when somebody moves or removes a test. Shuffling finds it on a schedule
instead.

This is a different failure from the one test selection finds. Selection
leaves a test out, which breaks a test that needed it to run. Shuffling runs
everything and changes the order, which breaks a test whose failure comes from
another test having run before it, and also catches a test that needs a
particular predecessor rather than merely some earlier state.

The seed is the date on which the commit under test was committed, taken in
the Pacific time zone and written `YYYYMMDD`. It is read from git as the
committer date, not the author date, so a rebased commit takes the day it was
rebased. Each runner prints it:

```text
Test order shuffled with seed 20260922. Set CF_TEST_SHUFFLE_SEED=20260922 to run this order again.
```

So one commit runs in one order wherever and whenever it runs. Every job of a
continuous-integration run agrees, a re-run of that job days later agrees, and
a checkout of the commit on a workstation agrees. The order moves on as commits
are made, to a new one each Pacific day. Uncommitted edits run in the order of
the commit they sit on. Outside a git checkout the seed is today's date.

Setting `CF_TEST_SHUFFLE_SEED` to any non-negative integer runs that order
instead, which is how a different order is tried against the same commit.

It matters that a commit never runs in two orders. This repository decides a
test is flaky by seeing it pass and fail at the same commit, and withholds a
test that flakes often enough from pull requests. An order-dependent test run
in two orders at one commit has exactly that signature, so the tests this is
meant to surface would be withheld instead of fixed. With one order per commit,
an order-dependent test fails every time its commit is run, until somebody
fixes it. The test records carry the seed each run used, and
[test selection](test-selection.md) compares outcomes only between runs that
agree on it, so a run under an override is not read as a flake either.

#### Fixing a flaky test

The tests withheld as flaky, with the runs each one passed and failed in at one
commit, are served by the dashboard as JSON at
`/labs/test-selection/flaky.json`, on the dashboard's tailnet host,
`https://dashboard.<tailnet>.ts.net`. The cfs repository's are at
`/cfs/test-selection/flaky.json`, and everything below holds for them under
`/cfs` in place of `/labs`.
["Flaky tests as JSON"](../../dashboard/README.md#flaky-tests-as-json)
defines its fields. Start fixing a flaky test from there. A recent
`lastFailure` says the test failed lately, so it has probably not been fixed. A
`lastFailure` that is weeks old suggests the test has been fixed and is waiting
for its share to fall. An old `lastRun` suggests the test is no longer in the
tree. A failing run's `url` opens its workflow
run attempt on GitHub, and the failure is in the log of the job its `job` names.
A run on a workstation has no `url`.

A test whose `fix` has the status `tentative` has been marked as fixed and has
not failed with the fix since, so it needs no fixing. Once your own fix of a test
has merged, mark the test in the same way, so that the dashboard stops asking for
it to be fixed: send a `PUT` naming the merged commit and the tests it fixes to
`/labs/test-selection/flaky/fixes`, as ["Marking a flaky test as
fixed"](../../dashboard/README.md#marking-a-flaky-test-as-fixed) describes.

#### Tomorrow's seed, run a day ahead

The order changes with the first commit of each Pacific day, so a test that
the new order breaks starts failing on that commit, whatever the commit
changed. The Tomorrow's Test Order workflow,
`.github/workflows/test-order-tomorrow.yml`, runs the next day's seed a day
ahead, so that such a test can be found and fixed before the day it would
break.

The workflow runs the suites once for each seed, the first time it finds that
the CI workflow passed on the head of `main`. A head that CI has not passed on
would fail the run for reasons unrelated to the order. The workflow starts each
time the CI workflow finishes on `main`, and a run goes on to decide only when
that CI passed on a push. It also starts at 11:17 UTC every day, for a day when
nothing lands. That is 04:17 in the Pacific zone in summer and 03:17 in winter,
early on a Pacific day either way, so a scheduled run that GitHub starts hours
late still asks for the same seed.

Each run asks `deno task -q test-seed --tomorrow` for the seed of the next
Pacific day. The `test-order-tomorrow` tool of `tasks/ci.ts`
(`base/ci/src/test-order-tomorrow.ts`) then decides whether to run the
suites. It says yes when CI passed on the head of `main` and no other run has
run that seed, whatever came of that run. A run checks out the head of `main`
as it stood when the event that started the run fired, which is not always the
commit whose CI run just finished. The runs that decide wait for one another,
so that each sees what the run before it did. A run dispatched by hand runs the
suites without asking, which is how to run a seed again, and it counts as
having run the seed.

A run that goes ahead calls the CI workflow at the head of `main` with the
seed, which runs every CI test suite under it. When a test fails, the run
fails. The run's checks on the commit are listed under "Tomorrow's order"
followed by the seed, apart from the checks of the commit's own run. That
name is how the `test-order-tomorrow` tool finds the runs of a seed. When
another workflow calls the CI workflow, it skips `Status`, which holds the
coverage and topology checks. It also skips the build, attestation and deploy
jobs. The records relay follows the workflow, and its
records carry the seed they ran under, so [test selection](test-selection.md)
keeps them apart from the commit's own runs. Test selection reads them as runs
on the default branch, since they ran its own head.

The order a run takes depends on the set of test files as well as the seed:
`deno test --shuffle` and the runners this repository owns permute the whole
list, so adding or removing one test file can move every other file.
The next day's commits therefore run the next day's seed over a set of files
that commits made in between may have changed. What the run gives is one more
order, on a day's notice, that no commit has taken yet.

To run a failing order again locally, set `CF_TEST_SHUFFLE_SEED` to the seed
the run printed.

#### What gets reordered

`deno test --shuffle=<seed>` reorders the files of a run, and within each file
the top-level registrations — a `test()` call, or a top-level `describe()`. It does not reorder the steps inside a registration, and an
`it()` inside a `describe()` is a step.

What each of those can catch follows from how Deno runs a file. Each test file
gets a realm of its own, with its own module instances, globals and built-in
objects, so nothing held in JavaScript passes from one file to the next. File
order therefore matters only for state the process holds: environment
variables, the filesystem, the working directory, native libraries loaded
through FFI, and network ports. Order among a file's top-level registrations
reaches everything in that file's realm — module-level state, a singleton, a
global a test replaced and did not put back — which is where the shuffle has
found most of what it has found.

A file written the way [unit-test-coding-style.md](unit-test-coding-style.md)
asks, with a single top-level `describe()` holding everything, is one
registration, so its cases keep their order. A dependence between two `it()`
calls in one `describe()` is still the author's to avoid, and [Every test has to
pass on its own](#every-test-has-to-pass-on-its-own) above is the rule that
covers it.

The runners this repository owns reach further, because their order is ours to
choose:

- `deno-web-test` shuffles both the files of a run and the tests inside each
  file, since it drives the browser harness one test at a time and picks which.
- `bin/cf test` runs actor steps in the order the scenario declares.
  Use `--seed` to reproduce a run. The standalone default is zero.
- `deno task integration pattern-tests` passes the run seed to `bin/cf test`.

#### Writing a task that runs tests

A `deno test` written anywhere in this repository takes the seed from the root
`test-seed` task, and passes `--no-check`, since the type check is a suite of
its own. In a package, that is its `deno-test` task, which its `test` task runs
through `tasks/run-member-tests.ts`:

```json
"deno-test": "deno test --shuffle=$(deno task -q test-seed) --no-check --allow-read test/"
```

`deno task -q test-seed` resolves to the root task from any directory inside
the checkout, prints the seed on standard output and the line naming it on
standard error. `deno task check-test-shuffle` fails when a command that
starts a test runner does not carry a seed, and lists the runners this
repository owns along with the ones whose order is the test.

A `deno test` that TypeScript starts is built as an array of arguments, and
the seed goes into that array as it is written:
`["deno", "test", "--no-check", shuffleFlag(shuffleSeed()), ...files]`, with
both functions from `@commonfabric/test-support/shuffle`. In a runner that has
called `pinShuffleSeed()`, `shuffleSeed()` returns the seed that call settled.
The processes the runner starts inherit that seed through the environment.

The check reads every tracked TypeScript file except test files and the
implementation of a runner that forwards its caller's flags. In those files it
looks at two kinds of array: one that starts `"deno", "test"` or
`Deno.execPath(), "test"`, and the `args` array of a `new Deno.Command()`
whose program is `deno`, when that array starts with `"test"`. Such an array
passes when one of its elements is a string writing `--shuffle=` and a seed, or
a call to `shuffleFlag()`. A spread element never counts, because the check
cannot see what it holds. An array that starts with `"deno"` or `Deno.execPath()` and goes
on with anything other than a plain string, such as `["deno", ...args]`, may
run `deno test`, so it is held to the same rule; write a `deno test` command as
one array.

`base/test-support/src/shuffle.ts` holds the seed and the permutation.
`tasks/test-topology.test.ts` fails on a `deno test` that a manifest, a
workflow, or a shell script writes without `--no-check`; a lane passes the flag
to every `deno test` it builds whatever the task says.

### Browser windows

`ShellIntegration` launches browsers headlessly when `HEADLESS` is unset or
empty. `HEADLESS=1` and `HEADLESS=true` also select headless mode. Use
`HEADLESS=0` or `HEADLESS=false` to watch a test that uses `ShellIntegration`.

The shell reload test in `runtime/shell/test/row-shell-browser.test.ts` uses
the Playwright `chrome()` helper in `runtime/client/integration/browser.ts`.
That helper ignores `HEADLESS` and defaults to headless mode. Its third
argument controls the mode. Pass `false` to show the browser.

`Browser.launch()` defaults to headless mode independently of the environment;
its `headless` option selects a different mode. `deno-web-test` also defaults
to headless mode, with its override in `deno-web-test.config.ts`.

### Browser tests in agent sandboxes

Headless Chrome registers with AppKit and needs Launch Services and
WindowServer, which the macOS agent sandbox can deny, aborting Chrome during
startup. That abort is an artifact of the sandbox rather than a test result,
and the same sandbox reproduces it. So a browser command runs outside the
sandbox: when the harness reports the session as already unsandboxed, run the
command; when it reports otherwise, request unsandboxed execution instead of
trying it there first. Read that from the harness's own report of the session,
not from an escalation option being available — a harness may offer one to a
session that has no sandbox to escape.

The following repository commands and test paths launch a browser:

- The root `deno task test` command, which reaches browser-backed workspace
  package tests.
- The unfiltered root `deno task integration` command. With no target, it
  includes browser tests from `shell` and `client`. Unfiltered runs for either package also launch Chrome.
- A filtered integration run when the selected test launches a browser. A
  package name associated with browser tests does not by itself establish that
  a filtered test launches one.
- The `deno task test-gap` command, whenever what it chose to run includes
  browser tests; its dry run lists the units it would run, with their suites.
- Tests that run `deno-web-test`, call `Browser.launch()`, or bind a
  `ShellIntegration` lifecycle.

An `@astral/astral` import alone is not proof that a test launches Chrome. It
can be a type-only import or support a fake browser. When it is not clear
whether a focused test starts a browser, inspect its suite setup and launch
call path before running it.

Deno's `-A` flag changes Deno's permission checks but does not escape the outer
agent sandbox. Chrome's `--no-sandbox` flag disables a different protection;
do not add it as a workaround.

If a browser command did run inside the agent sandbox, disregard its
browser-startup failure and rerun it outside the sandbox before interpreting
the test result.

### Starting Chrome without the launcher

Astral's `launch()` and the integration browser launcher in
`runtime/integration/browser-process.ts` both build Chrome's arguments with
Astral's `generateBinArgs`. Those arguments include `--use-mock-keychain`, which
makes Chrome on macOS use an in-memory keychain in place of the login keychain,
and `--password-store=basic`, which makes Chrome on Linux keep its secrets in
the profile in place of the desktop keyring.

Code that runs the Chrome binary itself, such as a script that spawns it with
`Deno.Command`, builds its arguments with `generateBinArgs` or passes both
flags. Without `--use-mock-keychain`, Chrome on macOS reads its "Chromium Safe
Storage" item from the developer's login keychain when it starts. The item's
access list names each browser binary it trusts by a hash of that binary's
signed code, and each Chrome build has a different hash. When the binary being
run is not on that list, as with a Chrome for Testing build other than the one
that created the item, macOS shows a dialog asking the developer for their login
keychain password.

### Browser process cleanup

The integration browser launcher uses the installed Chrome selected by
`runtime/integration/astral-adapter.ts`; `ASTRAL_BIN_PATH` overrides that
selection. Chrome launches include `--disable-updater-scheduler` so an
ephemeral test profile cannot start maintenance of the installed browser.
Detached updater crash handlers can inherit Chrome's stderr and keep it open
after the browser exits. Chrome's own crash reporting remains enabled.

Each browser launches in its own Unix process group. `BrowserProcess.close()`
sends `SIGKILL` to that group, including renderers that outlive the root, and
waits for root exit and both output streams to reach EOF before profile removal.
Test callers dispose their page runtimes and collect coverage before closing the
browser. Process termination does not wait for the browser's event loop to
handle a signal. An output reader failure is propagated after the browser
process has been reaped. A browser's exit and its output reaching EOF are
separate events: inherited descriptors can outlive the process that opened
them. Detached crash handlers can outlive the group and remain covered by the
EOF wait. When investigating a teardown stall, capture every holder of the
pipe, including renderers and detached updater processes, and record assertion
completion separately from suite and process completion.

A browser also ends with the process that launched it, whether or not anything
closed it. An `afterAll` does not run after an uncaught error ends a test file,
and nothing runs after `SIGKILL`, so this cannot be left to the test process.
`spawnBrowserProcess()` in `runtime/integration/browser-process.ts` starts
Chrome through a short shell program, which leaves one background job in the
browser's process group. The job blocks reading a pipe that only the launching
process holds open. The kernel closes that pipe however the process ends, and
the job then sends `SIGKILL` to the group. The profile directory stays behind in
that case, because removing it is `Browser.close()`'s work.

On macOS, a running test's browser and a leftover one differ in their parent and
their output pipes. A running test's browser has the test process as its parent,
and `lsof` shows a peer on its standard output and standard error. A leftover
browser has PID 1 as its parent and no peer on either pipe, and nothing can give
it back a reader. Stop a leftover browser by its PID, since other test runs on
the machine may be using browsers that look the same by name.

Browser tests require macOS or Linux. The launcher rejects other platforms
before it starts a browser.

### Focused browser regressions

A package can reserve a `*.browser.test.ts` file for DOM behavior that needs a
real browser but not a running shell or server. The name is the whole
of the wiring. Every package that splits its tests this way matches
`*.browser.test.ts` twice: once as an `--ignore` pattern that keeps the file out
of plain `deno test` discovery, and once as the argument list handed to
`deno-web-test`. Adding a browser test means naming the file and nothing
further.

The two matches sit on two task lines, `deno-test` and `browser-test`, which
the package's `test` task runs in turn. What matters is that both are the same
glob, so neither can fall behind the other. The test topology reads the second
one to find the files the browser half runs. The package-level task remains the
one command authors and the root workspace runner invoke, and it owns every
step. Dashboard also sets `test.exclude` in `dashboard/deno.jsonc` so that
direct `deno test dashboard/` runs omit the same browser files. Keep that
pattern in sync with the task lines.

The glob hands its files to `deno-web-test` in the order the shell expands
them, which is alphabetical rather than the order anyone chose. Tests in one
file share a browser with the tests in the others, so a file that only passes
after some particular sibling has run is relying on something no longer written
down anywhere. Each file has to stand on its own.

A package that runs the files of its `test/` directory in a browser as well as
in Deno, as `base/identity` and `base/static` do, hands that directory to
`deno-web-test`. Test files elsewhere in the package, such as `base/static`'s
`scripts/*.test.ts`, run in Deno only. The name still decides which files the
plain `deno test` pass leaves out.

Name a test that way whenever it needs a browser, including when its subject is
not a component.
`runtime/ui/src/v2/components/cf-svg/sanitize-svg.browser.test.ts` needs a
browser for `DOMParser` and for nothing else. Under any other name the glob
does not reach it and the plain `deno test` pass collects it instead.

Do not guard the body with `typeof document === "undefined"`. A file the glob
routes always has a document. The guard turns a file that reached the wrong
runner into a reported pass over zero assertions, which is how such a file goes
unnoticed.

A `KeyboardEvent` a test dispatches is untrusted: listeners see it, but the
browser takes no default action, so it moves no focus and checks no checkbox.
A test of Tab order, or of what a key does by default, presses the key through
`pressKey` from `@commonfabric/deno-web-test/commands`, which
[the deno-web-test README](../../runtime/deno-web-test/README.md#pressing-keys)
describes.

Use this route for a narrow browser boundary such as event propagation or
layout API behavior. Use the browser integration lane when the test needs the
running product, multiple identities, durable state, or worker behavior. Pair
a focused browser regression with a plain Deno unit test for any extracted
policy or state machine, because code executed inside Chrome does not enter
Deno's V8 coverage profile.

### Running integration tests

Use `deno task integration [package] [file filter]`. The shell and client
suites build the native binaries and browser assets, then manage their own
test servers. For example, `deno task integration shell row-shell-browser`
runs the Chrome reload test. When invoking the harness directly, set
`CF_INTEGRATION_ENGINE=row` and supply the visiting identity to
`ShellIntegration.goto`. See [UI testing](UI_TESTING.md).

For a signed harness deployment, run these commands in `runtime/core/`.

```sh
cargo build --locked --workspace --bin cf
cargo test --locked --workspace --test fabric -- --include-ignored
```

### Tests that start Deno

For deliberate import-map and lockfile changes, follow the
[dependency maintenance guide](DEPENDENCIES.md). This section covers the
separate requirement that verification tests preserve the checked-in graph.

Dependency installation and verification are separate parts of CI. Installation
may fetch registry metadata and package contents. Verification must use the
dependency graph recorded in `deno.lock` without resolving package versions
again.

Use `@commonfabric/test-support/isolated-deno` when a test starts another Deno
process. Its check helper copies the lockfile and runs `deno check` with frozen
dependency resolution. A generated config may change compiler options, but it
must preserve the root config's imports and workspace members. Package imports
already come from each workspace member's config and must not be copied into
the generated root config.

This boundary keeps a verification test independent of mutable registry
metadata. It also makes an accidental dependency graph change fail as an
out-of-date lockfile instead of silently resolving a different graph.

Both helpers start the Deno that is running the test, found through
`Deno.execPath()`. Starting the program named `deno` instead would find whatever
copy comes first on `PATH`, which is a different version than the pin in
`mise.toml` on any machine whose shell Deno is not that pin. The versions share
one cache directory and each reads transpiled sources only from its own part of
it, so a test that collects a coverage profile under one version and reports it
under the other gets a report with every file missing.

Deno resolves an allowlist entry of `deno` through `PATH` as well, so
`--allow-run=deno` refuses the very binary the test is running under. Name that
binary instead of widening the grant. A task line can compute it, because `deno`
inside one runs the Deno running the task whatever `PATH` says. The quotes keep
a path holding a space one argument:

```
--allow-run="$(deno eval "console.log(Deno.execPath())")"
```

A test launched from a script can read `Deno.execPath()` directly, as
`tasks/run-member-tests.test.ts` does with `--allow-run=${deno}`.

That a task's `deno` is the running one rather than one found on `PATH` is what
makes the computed form name the right binary, so
`base/test-support/src/isolated-deno.test.ts` holds it in place: it runs a
task with a decoy `deno` as the only entry on the child's `PATH` and fails if the
decoy is the one that runs.

The child also inherits the environment of the run that started it, which in CI
carries the recording variables, `CF_TEST_SKIP_LIST` among them. A test that
starts a child naming its own tests names those variables too, and
[test-records.md](test-records.md#covering-a-new-test-surface) says which and
what to set them to.

The inherited environment includes `DENO_COVERAGE_DIR`, so under coverage a
child Deno writes coverage profiles of its own as it exits. A signal that
reaches a child while it is exiting either loses its profiles or leaves one
truncated, and one truncated profile makes `deno coverage` refuse every profile
of that suite and member, whose report then holds no coverage at all. So a test
whose child is done, or is waiting only on input the test controls, ends it by
closing that input and then awaits its `status` rather than sending it a signal.
A test whose subject is a child killed while it runs is not in that position:
the kill loses that child's coverage, but it cannot truncate a profile.

A web worker that a test starts writes coverage profiles too, and it writes them
while it shuts down, after `terminate()` has already returned. A process that
exits before that write finishes loses the worker's profiles or leaves one
truncated. A `Worker` object gives no signal when its shutdown is done, but in
Deno a Web Lock that a web worker holds is released only when the worker's
runtime is torn down, which comes after that write.
`@commonfabric/platform/worker-lifetime` is built on that. The worker calls
`holdWorkerLifetimeLock()` and posts the name it returns no later than the
first reply its creator waits for, and the creator ends the worker with
`terminateWorker()`, which settles once the worker has been torn down. Where the
worker could take no lock, as where Web Locks are missing or refused, the name
is `undefined` and `terminateWorker()` settles as soon as `terminate()` returns.
A test, a test harness, or a runtime transport that starts a Deno web worker
ends it that way. A termination needs the wait wherever it can be the last thing
its process does, and under a shuffled order, or in a lane that runs one test
from a file, any test's termination can be.
A Node `worker_threads` worker
cannot be waited for this way, because Deno releases its locks when it is
terminated.

### Test Structure

- **Unit tests**: Use `describe`/`it` from `@commonfabric/test-support/test` with `@std/expect` for assertions
- **Integration tests**: Executable scripts that test end-to-end workflows against a running API
- **Test files**: Named `*.test.ts`

**Unit test example:**

```typescript
import { expect } from "@std/expect";

import { isDeepFrozen } from "@commonfabric/data-model";
import { describe, it } from "@commonfabric/test-support/test";

describe("deep-freeze", () => {
  describe("isDeepFrozen()", () => {
    it("returns `false` for a plain unfrozen object", () => {
      expect(isDeepFrozen({ a: 1 })).toBe(false);
    });
  });
});
```

Note the shape: one top-level `describe()` named after the file under test, a
nested `describe()` per function, and an `it()` reading as a verb phrase that
completes the word "it".
[Unit test coding style](unit-test-coding-style.md) covers that shape in full:
where a test file goes, what it is called, how class and function tests nest,
which assertions to reach for, the matcher traps that produce a green test
proving nothing, and what rewording a description costs in recorded history.

For a browser test that installs a pattern and opens it as two users, see
`runtime/integration/test/row-harness.test.ts`.

## Related documentation

- [Test records](test-records.md) and [test selection](test-selection.md)
  explain how lane runs are recorded and chosen.
- [Waiting in tests](waiting-in-tests.md) covers observable completion.
- [Coverage](COVERAGE.md) describes measured sets and their baselines.
- [CI performance](CI_PERFORMANCE.md) and [benchmarks](BENCHMARKS.md)
  cover measurement and timing.
