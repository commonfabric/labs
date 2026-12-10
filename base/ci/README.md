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
  `owes()` for Deno's coverage.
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
chosen by score by n. The `ci:` namespace holds these run-size labels alone. A
repository adds no other `ci:` label, and the lane-count job refuses any label
beginning `ci:` in another form. A need such as "run this lane when that file
changes" or "always run this suite" is expressed in the topology, as a suite, a
variant, or a `reachedBy` declaration, not as a label.

## Declaring suites

A `Suite` (`./suite`) is one test surface: what setup it `needs`, the `units` a
lane can be pointed at, how it recognizes its own records (`recordSurfaces`,
`variant`, `locate()`), which of its units its runner always runs whole, and the
`command()` that runs a chosen set of units, given a `CommandContext` that says
where its output, spool, skip list, and coverage go. A suite may declare
`measured` sets, each a member's lines measured by some of its units, and the
coverage gates are one more suite, built by `coverageGateSuite(suites,
members)`
(`./coverage-gates`), which a repository appends to its topology.

Most suites are `deno test` over files, which `fileSuite()` builds from
`FilePart`s: the package directory, the flags, the files, and the kind and scope
their records are written under; the command always passes `--no-check`, since a
repository's type check covers every file a test loads. A runner that writes
LCOV of its own, beside the V8 profiles Deno leaves, names in
`unscoredCoverageVariable` the environment variable it reads the directory for
those reports from; the full run hands it `lcov/unscored/<suite>` under the
lane's coverage directory, and the repository-wide figure reads those reports
while no measured set is scored from them.

A runner other than `deno test` writes what a run did in the results-file format
of `@commonfabric/test-support/records` into the spool the context names, reads
the skip list the context names, and shuffles by the seed from
`@commonfabric/test-support/shuffle`; the lane reads the spool rather than the
runner's output.

A capability opens a piece of setup once per lane and hands the suites that
asked for it the environment it exports. One whose state makes coverage measured
under it incomparable with a usual run, such as a cache it found empty, says so
in its `OpenCapability.incomparable`; the lane writes that to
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

| Module               | What it does                                                    |
| -------------------- | --------------------------------------------------------------- |
| `./lane`             | Runs, plans (`--dry-run`), or counts (`--lane-count`) one lane. |
| `./explain`          | Answers `dials`, `coverage`, `explain`, `plan`, and `health`.   |
| `./publish`          | Folds the store and creates the day's manifest.                 |
| `./coverage-gate`    | Judges the coverage gates the lanes measured.                   |
| `./coverage-comment` | Posts the comment the coverage gate wrote on a pull request.    |
| `./coverage-report`  | Publishes the full run's coverage figures.                      |
| `./coverage-metrics` | Scores a coverage report over a tree.                           |
| `./main-report`      | Tells a pull request what a later default-branch run found.     |
| `./check-topology`   | The drift guard.                                                |
| `./records-relay`    | Ships a finished run's records to the store.                    |
| `./records-compact`  | Rolls a day's records up.                                       |
| `./records-report`   | Reports slow tests from the store.                              |

Three take the same shape without a repository, since they read nothing of one:
`./write-coverage-lcov`, which converts profiles to LCOV as a lane does and
takes only the `tracks()` rule and the root of the working tree, so a
repository's script for it loads nothing else; and `./records-gather` and
`./step-summary`, which also run as scripts themselves. Labs' `tasks/ci.ts` is
the worked example: one table names each tool and the value its `main()` takes,
`LABS` or, for a tool holding a write token, `LABS_RECORDS`, and imports both
only when the tool is named; `tasks/ci-repository.ts` holds `LABS`.

## What a repository's workflows hold

The lanes' workflow, named by `Repository.workflow`, has:

- a job that runs the lane entry point with `--lane-count` (and the pull
  request's `--label`s) and hands every lane what it printed;
- a matrix of lane jobs, each running the lane with `--dry-run` and then with
  `--described`, uploading its coverage directory (`coverage/`) as
  `lane-coverage-<job>-<lane>` and gathering and shipping its spool with
  `records-gather` as `test-records-<job>-<lane>-a<attempt>`;
- a final job that downloads the lanes' coverage, runs the coverage gate (and on
  the default branch, the coverage report), and ships what those recorded the
  same way.

Beside it: a workflow that runs the relay on each finished run, one that runs
the publisher daily, one that runs the compactor, and, for comments on pull
requests, one that posts the gate's comment and one that runs the main-run
report after each default-branch run. Each keeps its own file in the repository
it serves, because the credentials that write the store are granted to a
workflow file of that repository.
