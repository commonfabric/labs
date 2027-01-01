# `@commonfabric/ci`

The continuous-integration machinery that plans, runs, and judges a repository's
test runs: the lane runner, the planner and the daily publisher that selection
rests on, the coverage gate and report, the relay, compactor, and gatherer that
move test records into the record store, the main-run report, and the drift
guard that keeps the topology complete. Labs runs its own continuous integration
through it, and any other repository runs the same code over its own suites by
describing itself in one value.

The record format, the manifest format, the skip list, the results-file format,
and the store clients are not here; they are in
`@commonfabric/test-support/records`, which this package builds on.
`docs/development/test-selection.md`, `docs/development/test-records.md`, and
`docs/development/COVERAGE.md` describe the system this implements, with labs as
the worked example, and `docs/specs/test-selection.md` and
`docs/specs/test-records.md` specify it.

## Describing a repository

Every entry point is handed a `Repository` (`./repository`), and reads nothing
about a particular repository any other way. Every value that differs between
repositories, its name, store, workflow, dials, alias directory, suites,
capabilities, and coverage rules, is a field of that value, and
`src/repository.ts` documents each field. What an adopter needs beyond those doc
comments:

- A repository's `dials` are the `ChosenDials` (`./selection/policy`) it
  decides. Each entry point completes them once with `deriveDials()`, which adds
  the dials computed from them and refuses a set that breaks an invariant the
  planner relies on, such as fill shares that do not sum to one, a dial that is
  not a finite number, or a count that is not a whole number. `dialTable()` says
  what each dial does and which way to move it.
- A platform is a capability `platform(id, description, fullRun)`
  (`./capabilities`) builds, naming the kind of runner a lane runs on and when
  its suites run whole: on every push to the default branch (`every-push`), or
  only in the nightly run and under `ci: full` (`nightly`). A pull request or a
  push runs of a `nightly` platform only the tests the change makes mandatory,
  and starts no lane on it where there are none. Every suite a lane runs names
  exactly one platform among its `needs`, and the lanes of each are counted,
  packed, and run apart; the coverage gates over a platform's suites belong to
  it. Nothing names a default platform, so a repository whose suites all run on
  one names it on each.
- `COMMON_CAPABILITIES` (`./capabilities`) are the capabilities any repository
  can register: `deno`, `jq`, `browser`, `git-history`, and `github-api`. A
  repository spreads them into its registry and adds its own, such as a server
  its integration suites reach. The drift guard fails on a suite that needs a
  capability the registry does not declare.
- `CoverageSources` states a repository's rule for which files count once, as
  `tracks()` over the `roots` it names, walked without entering a directory
  `skippedDirectories` names. `group()` never names `workspace`
  (`WORKSPACE_GROUP`), the group of the repository-wide figure.
  `trackedSourceLineNumbers()` in `./coverage-metrics` counts a JavaScript or
  TypeScript file's lines, and `isCoverageIgnoredFile()` answers part of
  `owes()` for Deno's coverage. A repository whose producer reports every file
  it measures, as coverage.py does for the packages named in its `source`
  setting, makes `owes()` throw for those files. A counted file missing from a
  report then fails the gate or the figure, naming the file, rather than being
  charged in full or excused.
- `commonfabricStore(name)` (`./record-store`) is the shared store of the
  `commonfabric` organization: for `commonfabric/<key>`, the bucket
  `cf-ci-metadata` with the areas `<key>/test-records` and
  `<key>/test-selection`. A repository of the organization builds its `store`
  with it; any other names its own. `./record-store` imports nothing, so code
  that only reads or writes a store reaches nothing else of this package.
- GitHub requests (the coverage gate's parent runs, the main-run report, the
  coverage comment) name the repository the run is hosted in, which is
  `GITHUB_REPOSITORY` under GitHub Actions and `name` elsewhere, so a fork's own
  runs read and comment on the fork while their records still name `name`.

## Labels

A pull request's labels say how much its run runs, in one vocabulary every
repository uses: `ci: full` runs everything, and `ci: <n>x` multiplies the tests
chosen by score by n, which are none on a `nightly` platform. The `ci:`
namespace holds these and the labels a repository lists in `ownLabels`, which
the lane-count job passes over; it refuses any other label beginning `ci:`. A
need such as "run this lane when that file changes" or "always run this suite"
is expressed in the topology, as a suite, a variant, or a `reachedBy`
declaration, not as a label.

## Declaring suites

A `Suite` (`./suite`) is one test surface: what setup it `needs`, the `units` a
lane can be pointed at, how it recognizes its own records (`recordSurfaces`,
`variant`, `locate()`), which of its units its runner always runs whole, and the
`command()` that runs a chosen set of units, given a `CommandContext` that says
where its output, spool, skip list, and coverage go. Two suites may record on
one kind and scope, as long as each one's `locate()` claims only its own units'
records: the drift guard holds each identity, not each surface, to one claimant.
A suite may declare `measured` sets, each a member's lines measured by some of
its units, and the coverage gates are one more suite, which
`coverageGateSuite()` (`./coverage-gates`) builds from the suites and the
coverage members, and which a repository appends to its topology.

Most suites are `deno test` over files, which `fileSuite()` builds from
`FilePart`s: the package directory, the flags, the files, and the kind and scope
their records are written under; the command always passes `--no-check`, since a
repository's type check covers every file a test loads. A runner that writes
LCOV of its own, beside the V8 profiles Deno leaves, names in `lcovVariable` the
environment variable it reads the directory for those reports from.

Coverage goes in one directory per measured coverage member, which
`measuringInto(context, member)` names and which is absent where the batch does
not measure the member. A runner other than Deno, such as pytest with
pytest-cov, writes an LCOV report there, each invocation a file of its own whose
name ends `.lcov`, naming each source file by its path relative to the
repository root or by an absolute path inside the root, as `isCheckoutFile()` in
`./write-coverage-lcov` decides. A path relative to any other directory names
the wrong file, so coverage.py runs from the root or is configured to write
absolute paths. The lane converts the V8 profiles it finds there, joins every
such report to them, and rewrites absolute paths inside the checkout as relative
ones, so the coverage gate scores one report per measured set whatever language
wrote its parts. A report that cannot be read, or that names a file the checkout
does not hold, is left out of the set's report and fails the lane, naming the
report and the line, once the lane has done and said everything else it does on
the way out. A lane that converts nothing, because it was told to stop, leaves
each such report under `lcov/runner/` (`RUNNER_REPORT_DIR`) in its coverage
directory instead, which only the repository-wide figure reads.

A command that is itself the check, such as a linter or a repository gate, is a
check of a suite `commandSuite()` builds: one unit, run whole, holding one
identity, which the lane records from the command's exit status
(`Invocation.exitStatus`), so the command needs no wrapper of its own. A check's
`reachedBy` names the paths a change reaches it by as globs over
repository-relative paths (`ReachedBy`): a file, a directory such as `docs/`, a
name within a directory such as `src/lib/search/eval_*.py`, or `**`, which every
change reaches.

A suite whose units are paths, each one test recorded under its own path, such
as pattern tests, is one `pathSuite()` builds, given the command that runs the
paths it is handed as repository-relative arguments, such as `cf test`; it
measures into the directory `measuringInto()` gives its own name. A command
suite or a path suite asked for a unit it does not hold throws.

A suite of Rust tests is one `cargoSuite()` (`./cargo`) builds, over one Cargo
build configuration: the workspace, the `cargoArgs` every command takes (such as
`--locked`), the `features` its tests are built with, the variables its commands
run with, the commands and `cargo build` steps a batch runs first for the units
that need them (such as one writing fixtures some tests read, or a build of
another package's binary some tests start), and which tests marked `#[ignore]`
it runs. Its units are the targets `cargoTargets()` reads from the workspace's
manifests, each named by its root source file, such as `core/server/src/lib.rs`
or `core/server/tests/wire.rs`. `cargoCrates()` reads, from the same manifests,
each crate with the crates of the workspace it depends on, so that a repository
can make a check that builds a crate reachable by a change to that crate or to
any crate it depends on. The manifests are read without Cargo, so anything that
lists a repository's tests, a workstation's local run among them, needs no Rust
toolchain. The reading follows the part of Cargo's rules the workspaces it
serves use: members named by path, packages of the 2018 edition or later, the
targets Cargo finds in their usual places and those a manifest declares, path
dependencies between members, and features. A manifest that reaches past that
part, with a member glob, an `auto*` key, an inherited dependency or the like,
throws, naming the field, which is a reason to extend `src/cargo/manifest.ts`.
The check `src/cargo/metadata.ts <workspace>`, run where there is one, fails
where the reading differs from what `cargo metadata` says, and a repository with
a Rust workspace runs it over that workspace as a check of its own; the tests in
`test/cargo/` run it over their fixture. A target is reached by the files of its
modules, which `src/cargo/modules.ts` reads from its root by the rules rustc
follows, for the forms the runtime's crates use, and throws for any other form,
naming the file and the form. A test of a target is written in the files of the
nearest module around it that has files of its own, and a change makes it
mandatory only where it changes one of those. A target's names are qualified by
its file. A target whose manifest says `harness = false` runs whole, as one test
named for the target, and one whose binary lists no tests, as most binaries do,
is one test named for the target and skipped. `cargoSuite()` throws for a target
needing a feature the suite does not turn on. `featuresOff()` throws where a
feature the target needs and the suite leaves off is one another member can turn
on through its dependency on the target's package: Cargo unifies features across
the packages one build selects, so whether it builds the target would depend on
which packages a build selects with it. A library's doctests are not among its
tests: a repository whose libraries hold doctests runs `cargo test --doc` as a
check.

A batch of such a suite is one run of the driver `src/cargo/run.ts`. It builds
the batch's targets with one `cargo test --no-run --no-fail-fast --workspace`
that turns on the suite's features. A `cargo build` step selects the whole
workspace too, takes the suite's `cargoArgs`, and builds the binaries it names.
Cargo resolves features over the packages a command selects, so selecting the
whole workspace makes a batch's test build resolve features as
`cargo test --workspace` does, plus the suite's own features, and makes its
build steps resolve them as a plain `cargo build --workspace` does. A batch then
reuses what those commands and every other batch built. Cargo chooses targets by
kind and name across the packages it selects, so a batch also builds, without
running them, the other packages' targets of the kinds it chose, such as every
library's tests where it runs one. A target Cargo built no binary for fails with
the compiler's errors in it, or with every error of the build where none was in
the target itself. It asks each test binary for its tests with `--list`, records
each test the skip list names as skipped, and runs every other test in a process
of its own, from its package's directory, with the variables and library search
path `cargo test` would give it, in the order the run's seed shuffles them into
and one for each processor at a time (`jobs` sets another number). Each result
is in the spool as soon as its test ends. Where the batch measures a member, the
driver builds the workspace's own crates with `-C instrument-coverage` through a
`RUSTC_WORKSPACE_WRAPPER` kept in the workspace's target directory, so the
dependencies are the ones an uninstrumented build uses and both builds stay
cached side by side. The wrapper leaves out crates built for wasm32, which has
no profiler runtime. Each test runs with the same variable, so a program that a
test builds with Cargo itself is instrumented too. It can take the place of one
that the batch built, so the driver keeps a link to each of those until the
batch ends. The driver then writes an LCOV report of the member's measured
targets, and of the binaries the build wrote for them to start, both as they
were built and as the tests left them, with the toolchain's `llvm-profdata` and
`llvm-cov`. Listing a measured target's tests leaves a profile too, which runs
none of its code, so a measured target whose tests all go unrun, or that has
none, reports every line unrun rather than nothing. A binary holding none of the
workspace's instrumented code, such as the host's build of a crate written for
another architecture, has no coverage mapping, which `llvm-objdump` shows, and
is left out of the report. Every other instrumented process writes its profile
into the batch's own directory, outside the checkout. A suite needs the
capability `cargoCapability(directories)` returns, which a repository registers
under `cargo`. It provides the toolchain each listed directory pins and that
toolchain's `llvm-tools` component. The tests in `test/cargo/` drive Cargo over
a fixture workspace and need it too.

A runner other than `deno test` writes what a run did in the results-file format
of `@commonfabric/test-support/records` into the spool the context names, reads
the skip list the context names, and shuffles by the seed from
`@commonfabric/test-support/shuffle`; the lane reads the spool rather than the
runner's output.

A capability opens a piece of setup once per lane and hands the suites that
asked for it the environment it exports. Where several of a suite's capabilities
export `PATH`, each one's own directories are put before the lane's path, so a
suite finds every one's tools. One whose state makes coverage measured under it
incomparable with a usual run, such as a cache it found empty, says so in its
`OpenCapability.incomparable`; the lane writes that to
`coverage-incomparable.txt` beside its reports, and the coverage report marks
the repository-wide figure it publishes from such a run.

## Calling the entry points

Each entry point is a `main(args, deps)` a repository calls from a short script
of its own, and returns the status to exit with. `deps` holds the whole
`Repository` as `repository`, and may replace any live dependency the entry
point otherwise supplies itself, such as the root of the working tree (the one
the current directory is in, as `workingTreeRoot()` in `./working-tree` finds
it), the manifest source, the store client, git, or the environment (the
process's own), which is how the tests drive each one. The relay, the compactor,
and the records report are handed only the `RecordsRepository` part of a
repository (`./record-store`): its name, store, and alias directory, so a script
holding the store's write credentials loads nothing else of a repository's
description. The coverage-comment poster, which holds a token that writes to
pull requests, is likewise handed only that part's `name`.

| Module                  | What it does                                                                                 |
| ----------------------- | -------------------------------------------------------------------------------------------- |
| `./lane`                | Runs, plans (`--dry-run`), or counts (`--lane-count`) one platform's lane.                   |
| `./explain`             | Answers `dials`, `coverage`, `explain`, `plan`, and `health`.                                |
| `./publish`             | Folds the store and creates the day's manifest.                                              |
| `./coverage-gate`       | Judges the coverage gates the lanes measured.                                                |
| `./coverage-comment`    | Posts the comment the coverage gate wrote on a pull request.                                 |
| `./coverage-report`     | Publishes the full run's coverage figures.                                                   |
| `./coverage-metrics`    | Scores a coverage report over a tree.                                                        |
| `./main-report`         | Tells a pull request what a later default-branch run found.                                  |
| `./check-topology`      | The drift guard.                                                                             |
| `./records-relay`       | Ships a finished run's records to the store.                                                 |
| `./records-compact`     | Rolls a day's records up.                                                                    |
| `./records-report`      | Reports slow tests from the store.                                                           |
| `./test-order-tomorrow` | Decides whether tomorrow's order runs the suites at a head.                                  |
| `./records-local`       | Runs `-- <command...>` as one recorded local run.                                            |
| `./records-key`         | The personal key tool: `setup [--rotate] [--everywhere]`, `request`, `collect`, `uninstall`. |
| `./personal-key`        | What a key broker names, and where a workstation keeps the personal key.                     |
| `./records-certificate` | Makes a machine's own key pair, and the certificate its public half is registered as.        |

`./records-local` also exports `startRunRecording(repository)`, which a
TypeScript entry point awaits before its own run, and
`finishRunRecording(recording)`, which it calls after with the `RunRecording`
the first returned. `recordingChildEnv(recording)` is what it starts the run's
commands with: the spool in `CF_TEST_RECORDS_DIR`, the seed the run is stamped
with in `CF_TEST_SHUFFLE_SEED`, and in `CF_TEST_ROOT` the directory the process
was started in, with every symbolic link resolved, which its tests name their
files relative to wherever the commands themselves start, and whose topology
places their results. A repository starts it in its root. `startRunRecording()`
takes a `LocalRepository`: a `RecordsRepository`, the `topology()` of the
repository's `Repository`, and the `keyNames` saying where the personal key is
(below). A run records under that repository's name into its store. Shipping a
spool turns the results files its tests wrote into records as a lane running
each test file would: under the kind and scope, and with the names qualified by
file or not, as the command of the suite holding the file as a unit declares for
its results, in the suite whose variant the tests ran in, which the test module
marks its results with from `CF_TEST_RECORDS_VARIANT`. The topology is read only
for a spool that holds results, and a file no such command declares results for
is left out with a warning. Its `main(args, { repository })` takes
`-- <command...>` and runs the command, as one recorded run with those
variables, in the process's own working directory, whatever `INIT_CWD` an
enclosing `deno task` set. A repository wires it as one more tool of its own
dispatcher, handing it the repository's `LocalRepository`; cfs calls it so, as
`records-local -- <command...>`. A hangup, interrupt or termination signal sent
to it goes on to the command; it ships the run once the command has ended, and
exits with 128 plus the signal's number. An interrupt on a terminal, which
Ctrl-C sends to the command too, is not passed on, and the command's own status
stands.

`./records-key` takes no repository: its `main()` is handed what
`defaultDeps(broker)` builds from the `KeyBroker` (`./personal-key`), which
names the minting workflow, which takes `certificate`, `username` and `revoke`
inputs, the branch it is dispatched at, the `command` the repository's people
type to run the tool, which its messages repeat, and the `KeyNames`: the
directory, under the per-user configuration home, holding the key, the key
file's name, the directory and file names an older install can still use, which
the tool moves out of and removes, and what begins the address of each account
the broker registers keys with and the project those accounts are in. One key
serves every repository the broker reports for, so each names the same
`KeyNames`, and hands them to a run as its `LocalRepository`'s `keyNames`. A run
reads the key `CF_TEST_RECORDS_KEY_FILE` names; with it unset, the key file in
that directory under `$XDG_CONFIG_HOME`, or under `~/.config` where
`XDG_CONFIG_HOME` is unset or empty (labs' is
`~/.config/commonfabric/test-records-key.json`); with it empty, none, and
recording is off.

`./test-order-tomorrow` is handed, in place of a repository, the
`OrderRepository` it reads: the repository's name, its CI workflow, and the name
its tomorrow's-order workflow gives the job calling that workflow.

Four take the same shape without a repository, since they read nothing of one:
`./write-coverage-lcov`, which converts profiles to LCOV as a lane does and
takes only the `tracks()` rule and the root of the working tree, so a
repository's script for it loads nothing else; `./test-seed`, which prints the
seed a repository's test runners shuffle by, or with `--tomorrow` the next
Pacific day's, for a task to hand `deno test --shuffle=`; and `./records-gather`
and `./step-summary`, which also run as scripts themselves. Labs' `tasks/ci.ts`
is the worked example: one table names each tool and the value its `main()`
takes, `LABS` or, for a tool holding a write token, `LABS_RECORDS`, or the few
constants of `tasks/test-records-config.ts` a tool reads, and imports both only
when the tool is named; `tasks/ci-repository.ts` holds `LABS`.

## What a repository's workflows hold

The lanes' workflow, named by `Repository.workflow`, has:

- a job that runs the lane entry point with `--lane-count` and, on a pull
  request, `--base` and its `--label`s; on a push to the default branch,
  `--push --base <before>`, the commit before the push (`github.event.before`);
  and on any other run of it, such as the nightly one, `--full`. A repository
  with a platform run whole only nightly checks out, in this job, in that
  platform's lanes, and in the job running the coverage gate, history reaching
  `<before>` (`fetch-depth: 0`), since those lanes plan the push's change as a
  pull request would, with `--partial`, and the gate plans them again from the
  same words to know which gates they chose. Where `<before>` is not an ancestor
  of the pushed commit, as on a first or forced push or in a checkout too
  shallow to hold it, the count runs that platform whole instead. The job hands
  each platform's lanes that platform's entry of what it printed: an object
  naming, for each platform, `of`, how many lanes it takes, none where it has
  nothing to run, and `args`, the words each of them is told. A repository whose
  suites run on several platforms also tells each lane `--platform` and the name
  its entry is under; one with a single platform need not;
- for each platform, a matrix of lane jobs on that platform's runners, skipped
  where it takes no lane, each running the lane with `--dry-run` and then with
  `--described`, running a step that prepares for a capability, such as
  restoring a cache, only where the dry run's `capabilities` step output (a JSON
  array) holds that capability, uploading its coverage directory (`coverage/`)
  as `lane-coverage-<job>-<lane>` and gathering and shipping its spool with
  `records-gather` as `test-records-<job>-<lane>-a<attempt>`;
- a final job that waits for every platform's lanes, runs the drift guard's
  store half over their records where any lane ran (it fails on finding no
  records), downloads the lanes' coverage, runs the coverage gate, handed the
  whole count as `--count` (and on the default branch, the coverage report), and
  ships what those recorded the same way.

Beside it: a workflow that runs the relay on each finished run, one that runs
the publisher daily, one that runs the compactor, one that runs the suites in
tomorrow's order, and, for comments on pull requests, one that posts the gate's
comment and one that runs the main-run report after each default-branch run.
Each keeps its own file in the repository it serves, because the credentials
that write the store are granted to a workflow file of that repository. The
tomorrow's-order workflow names the job that calls the lanes' workflow
`<job> (<seed>)`, where `<job>` is the `OrderRepository.job` it hands
`./test-order-tomorrow` (labs' is `Tomorrow's order`), since that tool finds the
runs that have already run a seed by that job's name.

The relay's, the publisher's, and the compactor's steps are composite actions of
this repository, under `.github/actions/`, each taking the repository's
dispatcher script (the one that hands each tool's `main()` its repository value,
`tasks/ci.ts` in labs) and its constants, the Google Cloud project, the Workload
Identity Federation provider, and the service account, as inputs:

| Action                      | What its job does                                      |
| --------------------------- | ------------------------------------------------------ |
| `test-records-relay-decide` | Decides, holding no credential, whether a run ships.   |
| `test-records-relay`        | Ships the run's records, in a job run only if it does. |
| `test-selection-publish`    | Builds the day's manifest, then creates it.            |
| `test-records-compact`      | Rolls closed days of records up.                       |

A workflow that can obtain a credential runs only code from the checkout of the
default branch: its own repository's, and for a repository that vendors this
one, the vendored copy at the commit its default branch pins. It never checks
out or runs a pull request's code, not even a script or an action the pull
request changed, since anything it runs can read the credential. So such a
workflow is triggered by `workflow_run`, `schedule`, or `workflow_dispatch`,
never by `pull_request` or `pull_request_target`, and it uses these actions by
their path in its checkout: labs' own workflows as `./.github/actions/<action>`,
and a repository vendoring labs as `./<vendored path>/.github/actions/<action>`.

Nothing in the workflow keeps it on the default branch. `workflow_run` and
`schedule` run the default branch's workflow file, but anyone with write access
can dispatch a workflow on any branch, which runs that branch's file, and a
checkout naming no ref checks out that branch. What protects the credential is
the Workload Identity Federation provider alone: its attribute condition
requires the token's `ref` to be `refs/heads/<default branch>` and its
`workflow_ref` to be that one workflow file on the default branch (with the
repository's and owner's numeric ids, and the events the workflow is run by),
and the service account's binding names the same `workflow_ref`. A run on any
other branch, of any other workflow file, or in any other repository is refused
the credential. Labs' providers are in infra's `tofu/test-records`; a repository
adopting these actions configures its own the same way. The relay's first job
asks for no credential at all, so the job that does runs only for a run that
ships.
