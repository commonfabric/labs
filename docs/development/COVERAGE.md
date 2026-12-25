# Code coverage in CI

## How coverage is scored

Deno writes V8 coverage to `DENO_COVERAGE_DIR`. CI converts the reports to
LCOV. [The scorer](../../base/ci/src/coverage-metrics.ts) compares uncovered
lines over the tracked source of each measured set. Missing coverage can
charge a whole file, so check the member's selected tests, instrumentation
and source paths before treating a change as a new branch to test.

Keep branch coverage independent of machine load. Exercise error paths by
injecting failures, and signal completion through observable events.
[Waiting in tests](waiting-in-tests.md) gives examples.

## The measured-set gate and accepting debt

The only coverage check that fails anything is the measured-set gate, which
`Status` judges on every run. [The test-selection
guide](test-selection.md#the-coverage-gate) is how to operate it and read its
output, and [the test-selection contract](../specs/test-selection.md#coverage)
is what it promises. In brief:

- A **measured set** is one suite's tests over one workspace member's lines, and
  its **gate** is a test of its own, scored by what it has caught. A pull
  request may run the gate of a set its change reaches, and runs it when the
  score chooses it, as it would any test. Running the gate runs every one of the
  set's units with coverage on, and the gate adds the lanes' reports for that
  set together and scores them over the member's own tracked source, by the
  rules in [How coverage is scored](#how-coverage-is-scored). A gate the score
  does not choose runs nothing, and its set is reported as not measured.
- The **baseline** is what the same set measured at the newest `main` commit the
  branch contains. The full run on `main` writes each set's figure into the
  record store, the test-selection publisher carries the figures in the
  manifest, and the gate reads them from the manifest current at the commit
  under test. A set with no baseline the branch contains is reported rather than
  failed.
- A **rise** above the baseline fails the gate, unless the description accepts
  it, and a failing gate fails the pull request where the change reaches its
  set. Every line of the member that the set's tests newly cover lowers the
  count, so where the new code cannot all be covered, tests for other uncovered
  lines of the member bring the count back down.
- Every run records each gate it judged, a rise no acceptance covers as a
  failure, so that a gate's score reflects the rises it has found. The full run on `main` judges every
  gate and fails for none of them. It compares each commit against its parent's
  figure, read from the parent's own run once that run's `Status` has uploaded
  it, and reads the description of the pull request it merged for acceptances.

Accept a rise with a marker in the pull request's description, on a line of its
own and flush against the left margin:

```text
ACCEPT_COVERAGE_DEBT: runtime/navigation +12 lines
```

The marker names a workspace member that some measured set scores, at whatever
depth the workspace puts it — `connectors/github/connector` as well as
`runtime/navigation` — and accepts the rise for every measured set over that
member. An acceptance naming anything but a member some measured set scores
fails the gate, since nothing consults it. That covers a member with no measured
set, a source group such as `connectors` that holds members but is
none, a package that is not there, and a misspelling of one that is. Each is
refused rather than passed for an acceptance that had no effect. Two markers
naming one member also fail, since the author meant one number and would be
given the other.

The number is how far above the baseline the set may rise, not the total it may
reach. The gate passes the set when its uncovered-line count is at most the
baseline plus that number. Stating the rise is what makes the marker survive a
rebase: the baseline moves with the commit the branch contains, and a total
written for one baseline says something different against the next, while a rise
says the same thing against every baseline.

The left margin is what tells an acceptance from a mention of one. A description
can name the marker in a sentence, and can indent an example of it into a code
block, without either being read as accepting anything — or as a malformed
attempt at it. Indent the line to show the form, and write it flush to use it. A
line that starts with `ACCEPT_COVERAGE_DEBT:` and that the gate cannot read
fails the gate and says what form to write instead.

A pull request has at most one coverage comment, marked so that a later run can
find it. The gate writes the comment it wants, and the Pull Request Comments
workflow posts it from the base repository's context, to the pull request whose
head is the commit the run tested and to no other. A run whose gate failed posts
that comment or rewrites it in place with what it found. A run whose gate passed
rewrites an existing comment into a collapsed note saying so, and posts nothing
where there is none, since a pull request the gate never failed has nothing to
be told. A run whose tests failed scored nothing, so unless its gate found a
failure of its own, such as an acceptance it cannot read, it leaves the comment
as it was.

`Status` reads the description through the API when the gate runs rather than
from the event that started the run, so an acceptance written after the push
counts on a re-run.

### Measuring a before/after locally

The gate reports a set's total rather than a per-line diff, so localizing a rise
means measuring the same tests twice: once with the branch's tree, once with the
tree it will merge onto. Set `DENO_COVERAGE_DIR` for each run and convert with
`tasks/ci.ts write-coverage-lcov`, as a lane does, then compare the two LCOV
reports' zero-hit lines across the files the branch changed. Point `DENO_DIR` at
a new empty directory for each run, since each lane starts without V8's code
cache. With your usual Deno cache directory, a module that a test runs in a
subprocess reports its top-level lines as covered or not depending on whether
something had run it before. A new directory also lacks the native libraries
that FFI packages such as `@db/sqlite` fetch on first use, and a test that
allows network access only to `127.0.0.1` cannot fetch them, so copy the
`plug` directory from your usual Deno cache (the location `deno info` names)
into each new one.

Take both measurements from the same base. Rebasing between them straddles two
trees and the delta stops meaning anything, so rebase first and measure after.

To see the per-group counts of a local run, score its profile directory:

```bash
DENO_COVERAGE_DIR="$(pwd)/coverage-raw/local" deno task test
deno task ci coverage-metrics \
  --profile-dir="$(pwd)/coverage-raw/local" --root="$(pwd)"
```

A local group total will not match the repository-wide figure. That figure sums
a group over every suite that loads its files, and one local run loads a subset,
so the absolute numbers differ. The offset is constant between two runs of the
same tests, which is what leaves the delta comparable when the totals are not. A
measured set's figure is narrower still: only its own suite's tests, over only
its member's files.

To see which files a group's count comes from, add `--by-file`. The command then
prints one line for each file with uncovered lines, largest count first. Files
with equal counts are in path order, with paths compared character by character,
so that capital letters come before lowercase ones. A line gives the file's
uncovered line count, then `record` or `no-record`, then the file's
repository-relative path. A `no-record` file is one the report has no record
for, or only a record that names none of its lines. [Scoring](#how-coverage-is-scored) says what such a file is charged. The counts of
a group's files add up to that group's total. `--under` limits the listing to
the files at or below one repository-relative path, such as
`--under=runtime/navigation`. A path holding no tracked source file is an error.

`--lcov` reads an LCOV file in place of `--profile-dir`. One such file is the
combined report of a `main` commit, which gives
the per-file breakdown of the repository-wide figure. That report holds the
coverage of whichever lanes' reports downloaded, since the download step carries
on past a failure. When a lane's report is missing, the lines only that lane
covered count as uncovered, and a file only that lane loaded is charged as a
file with no record. Point `--root` at a checkout of the commit the report
measured. The list of files, and the charge for a file the report has no record
for, both come from that checkout.

Whichever way the report is read, the command refuses one that has no line of
any tracked source file the checkout holds. That is what a report of nothing
looks like, and what a report read against the wrong root looks like.

```bash
gsutil cp gs://commontools-build-artifacts/workspace-artifacts/labs-<commit-sha>.lcov .
deno task ci coverage-metrics \
  --lcov=labs-<commit-sha>.lcov --root="$(pwd)" \
  --by-file --under=runtime/navigation
```

## Coverage figures in the record store

A run's coverage figures travel to the
[test-run record store](test-records.md) as records. On a push, `Status` scores
them with `tasks/ci.ts coverage-report`, which writes each figure into the job's
record spool as a measurement named `ci-lane coverage …`, the way a lane records
measurements of itself: a count of uncovered lines per source group, `workspace`
among them, and per measured set, and a `cold` mark where some lane's coverage
was incomparable. [The record spec](../specs/test-records.md#recording) defines the names.
Its shipping step gathers them, and the relay stores them under the context it
composes for the job, which names the commit, the run, and whether the run was a
push to `main`. Every reader that builds anything per test already passes over
such measurements. `base/ci/src/coverage-report.ts` is the writer.

`Status` ships them only from a push, under the artifact suffix `coverage`
(`COVERAGE_ARTIFACT` in `@commonfabric/test-support/records`), which the
shipping action uploads as `test-records-coverage-a<attempt>`. It runs after
every lane has finished, whether the lanes passed or failed, unless the run was
cancelled, so a run that failed elsewhere still has its figures read.
`tasks/ci.ts coverage-report` publishes no figure for a measured set that a lane
marked as measured through a failure, so no baseline comes from a failing
run. The relay names the object
after the artifact, so a reader finds a day's figures with one listing that the
store filters by name, `COVERAGE_OBJECT_GLOB`, rather than by reading the day's
tens of thousands of objects.

Three things read them:

- The test-selection publisher collects each measured set's figure as a
  coverage baseline, against the commit the record's context names, from the
  objects it folds. It takes them from a run of the head of `main` that the
  fork flag does not mark, the same rule its fold uses for a run of the
  default branch, and keeps one per set per commit, the later run's where
  two measured the same commit. It carries the previous manifest's baselines forward and
  drops any older than `LOCAL_COVERAGE_BASELINE_DAYS`.
  `base/ci/src/test-selection/baselines.ts` is where that happens.
- The dashboard's coverage debt tile
  (`dashboard/coverage-debt-history.ts`) takes the `workspace`
  figure of every `main` run attempt of a day that has one, carries no
  `cold` mark, passed, is its run's latest attempt,
  and belongs to a run created no more than a day before that day, and
  charts the mean of each day's figures. The record store
  does not say whether an attempt passed, so the tile reads that from the
  dashboard's shared lists of GitHub workflow runs, and asks GitHub for
  the record of a run whose attempt is newer than those lists hold.
- The report a `main` run posts on the pull request behind it
  (`tasks/ci.ts main-report`) reads the figures out of the newest coverage
  artifact of the run and of the run before it, and compares the two. A run
  marked `cold` is compared only with another such run, since its group
  figures differ with nothing about the tests changed.

## Incomparable coverage and cold runs

A capability can report that setup changes the code its tests reach. Its
`open()` returns an `incomparable` reason. The lane writes those reasons to
`coverage-incomparable.txt` in its report directory, one per capability.
If any lane includes this file, `tasks/ci.ts coverage-report` marks the
run's measurements `cold`. The dashboard omits the run from its trend,
and the main report compares it only with another cold run.

## Which suite collects which coverage

The `workspace-unit` suite collects V8 coverage for the Deno tests of active
members. Each measured set owns a member's Deno tests and excludes its browser
tests. A pull request measures the sets its plan selects. A full run supplies
the coverage baselines and the repository-wide trend.

The frozen Cell members listed in `tasks/test-topology/unit.ts` contribute no
tests or measured sets. The runtime's Rust tests are measured per crate: each
crate of `runtime/core` is a coverage member over its Rust files, whose
measured set is the targets of that crate that build without features the
suite leaves off, which the `cargo` suite's driver builds with
`-C instrument-coverage` and reports as LCOV (`base/ci/README.md`, "Rust
suites"). Only Rust files inside `runtime/core` are counted, less what lies
under a `test` or `tests` directory, modules of tests (`tests.rs` and
`*_tests.rs`), build scripts, examples and benchmarks.
A crate whose code is all for wasm32 (`WASM_ONLY_CRATES` in
`tasks/test-topology/cargo.ts`) has no measured set, since the host's build of
it, which is what the tests run, holds none of that code, and its lines are owed
in the figures. The `cargo` suite is the only one that measures them, so a target needing a
feature, such as the harness's fault tests, counts towards no crate: the ignored and fault tests, the
runtime's checks, the suites of `tasks/test-topology/native.ts`, the
repository gates and the binary build collect no coverage.

A Rust test that runs `cargo build` or `cargo run` can replace a program in the
target directory that other tests of the lane start, because Cargo resolves
features for each command. In a batch that measures coverage, the driver gives
every test the setting that instruments the workspace's crates, except in a build
for wasm, and it keeps each program as the batch built it. The report covers that
program and the one that is in its place when the tests end. If tests build one
program in several ways, what ran only in a build between those two counts as
unrun. Such a build takes time in the lane, so a test that needs a plan compiles
it in its own process, as `compile()` in
`runtime/core/exec/tests/support/compiler.rs` does.
