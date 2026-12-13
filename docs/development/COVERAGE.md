# Code coverage in CI

This repository measures code coverage in two different ways, because it runs
two different kinds of code. The numbers read correctly only when the two are
kept apart, and the same distinction decides which suite collects which kind of
coverage.

Coverage is read two ways as well. The repository-wide figure, measured by the
full run on `main`, is a trend: the dashboard shows it and nothing fails on it.
The measured-set gates are the only coverage check that fails anything. Each
compares one suite's tests over one workspace member's lines against what the
same set measured on `main`, and each is a test a pull request runs when its
score earns it a place.

The lanes that measure, the scoring, the gate, and the report are the workspace
package `@commonfabric/ci` (`base/ci`), which holds nothing particular to one
repository. Like every other workspace member, `base/ci` carries a measured set
over its own tests and is a source group of its own in the figures, and
`tasks/typecheck.ts` checks it, so the continuous-integration code is gated as
the rest of the repository is. A repository describes its coverage in the `coverage` field of the
one `Repository` value (`base/ci/src/repository.ts`) it hands every entry
point. `members()` lists each `CoverageMember` a measured set may be declared
over: a name, the identity scope its gate records under, and the files and
directories holding its source. A file belongs to the member listing the
longest path that holds it; scoring throws where two members list one path, or
where a member lists a file `sources` does not count. `excluded` names the
members that carry no measured set, each with why. `sources` is the repository's
`CoverageSources`, which says which files the figures count (`tracks()` for one
path, over the `roots` the library walks for a tree's list, entering no
directory `skippedDirectories` names), which source group a file's figure rolls
up into (`group()`, which may not name `workspace`, the group of the
repository-wide figure, so reading a counted file given it throws), which `TN:`
names of an LCOV report its own instrumentation writes (`instrumented()`, so a
report naming any other fails loudly), and whether a counted file that a report
holds no record of owes its lines (`owes()`). The lines of a counted file that
count are the library's rule for JavaScript and TypeScript. This repository's
value is `LABS` in `tasks/ci-repository.ts`, which takes its members from
`coverageMembers()` and its exclusions from `EXCLUDED_FROM_COVERAGE_GATE`, both
in `tasks/test-topology/unit.ts`. Its source rules are `LABS.coverage.sources`,
which states `owes()` itself and takes its path rules from
`tasks/coverage-paths.ts`. The rules this document states about which files and
lines count are those.

## Two kinds of code, two coverage mechanisms

### Runtime and framework code is measured by Deno's V8 coverage

The packages that make up the Common Fabric runtime (api, runner, identity,
memory, and the rest) are ordinary TypeScript modules. Deno loads and runs them
directly, so Deno's built-in V8 coverage can record which of their lines ran. A
lane turns this on for a batch by setting the `DENO_COVERAGE_DIR` environment
variable. A suite whose runner is `deno test` over files sets it to a directory
for that suite and that workspace member. `pattern-unit` and `pattern-reload`
build their own command lines and set it to one directory named for the suite.
After the batch finishes, the lane converts each such directory into one LCOV
report with `writeLcovReport()` from `base/ci/src/write-coverage-lcov.ts`, and the
lane job uploads its reports as the `lane-coverage-tests-<lane>` artifact.
[Which suite collects which coverage](#which-suite-collects-which-coverage) says
which batches a lane measures.

A focused `*.browser.test.ts` file run through `deno-web-test` executes its
application module inside Chrome. That browser execution proves DOM behavior,
but it does not enter the Deno V8 profile. Put reusable policy and state
transitions in an ordinary source module and exercise them from a plain Deno
unit test as well; keep the browser case for the boundary only a real DOM can
prove.

A component in `runtime/ui` does not need a browser to render. A plain Deno
test that imports `runtime/ui/src/v2/test-utils/dom.ts` ahead of anything that
loads Lit
gets a happy-dom document, in which the component connects, renders into its
shadow root, and answers events, and Deno's coverage records what it ran.
`cf-toggle.test.ts` is the worked example. What happy-dom does not implement,
such as layout and real focus, still takes the browser case.

Do not name a source file so that its path ends in `test.ts` (or `test.tsx`,
`test.js`, `test.mjs`, `test.jsx`). `deno coverage` takes those for test files
and leaves them out of the report, even though V8 records them and even if
`--exclude` is overridden. The debt metric reads a missing report entry as a
file no test ever loaded and charges every one of its lines, so a well-tested
file scores as entirely uncovered. This is why the `cf test` command lives in
`commands/test-command.ts`.

#### A file can also drop out of the report on its own

`deno coverage` builds the report from each covered file's transpiled form in
the Deno cache rather than from the source on disk. A file whose transpiled form
is absent from the cache is left out of the report, with a warning on stderr and
no change to the exit status. Because the debt metric charges every line of a
file that has no report entry, such a drop reads downstream as a coverage
regression that no change in the tree explains.

`deno coverage` says which of two things happened, in two different messages,
and the conversion in `base/ci/src/write-coverage-lcov.ts`, which
`tasks/ci.ts write-coverage-lcov` runs as a script, acts on the difference:

- `Missing transpiled source code for: "<url>"` — the source is on disk but the
  cache holds no transpiled form of it. For a file the debt metric tracks that is
  a file the report should have carried: the script names those files and exits
  non-zero, after writing the report of what did convert so it can be read while
  the cause is found. Three things cause it. The profiles were collected by one
  Deno version and reported by another, which happens when a test starts the Deno
  on `PATH` instead of the Deno running it. Or they were collected from a working
  directory under a different Deno configuration, because the cache key covers
  the configuration in scope where the file was compiled. Or the run that
  collected them could not write the cache at all, which is what an agent
  sandbox that denies writes to `DENO_DIR` produces: the tests pass, because
  the transpiled form is held in memory, and every file is then missing from
  the report, so `deno coverage` says the profile covered nothing rather than
  naming the denial. Collect coverage outside the sandbox.
- `Source not found for "<url>"` — the source is gone, so a test compiled the
  file and then deleted it. No report could name it, so the script warns and
  carries on.

A file the metric does not track is only ever warned about, whichever message it
came with, because its absence from the report costs nothing. The conversion asks
the repository's `CoverageSources.tracks()`, the rule the metric counts by, so
the two cannot drift apart; this repository's is `isTrackedSourcePath` in
`tasks/coverage-paths.ts`. That
covers a file outside the repository, which is what a test that copies a fixture
project into a temporary directory and runs Deno there produces, as well as one
inside it that the metric never charges for — anything under `docs/` or
`scripts/`, a test or fixture directory, a `.test.ts` or `.d.ts`.

An empty report is not a failure by itself. `deno coverage` calls it an error
when nothing survives its filters, which happens honestly whenever a profile set
covers only test files, since those are excluded by design. With no repository
file dropped, the script takes that emptiness at face value: it warns and exits
zero. It also warns and exits zero when it is given nothing to convert, because
the profile directory it is named is absent or holds only empty files. Any other
`deno coverage` failure is an error.

Every one of those paths writes an output file, so the script always leaves a
report, and its outcome is read from its exit status rather than from a missing
file. A lane converts only the profile directories its batches wrote, so it
never names the script an absent one. A batch whose tests never ran writes no
profile directory, so the lane converts nothing for it and writes no report for
it. A profile directory that holds only empty
files is converted, and its report is empty. What reads the reports decides what
an absent or empty one means: on a pull request, a coverage gate the plan chose
fails where its set's reports name no line of its member, as [Test
selection](test-selection.md) describes.

### Authored pattern code is measured by transformer instrumentation

Patterns (the user programs under `patterns`) are not loaded the way an
ordinary module is. Each pattern is compiled through the Common Fabric
transformer pipeline and then run inside a sandbox. Deno's V8 coverage never
sees the authored pattern statements execute, so it cannot report which lines of
a pattern ran.

To measure that, a `PatternCoverageCollector` is attached to the runtime. The
transformer then injects a coverage "hit" call in front of each authored
statement, and the collector receives the hits; the line numbers it records
point back at the authored pattern source.

A runtime constructed with `RuntimeOptions.patternCoverage` set instruments
every compile it performs, including the content-addressed cell-cache path a
piece load takes. The instrumented compile is keyed as a distinct cached
variant, so a coverage-on runtime never serves the uninstrumented bytes an
ordinary compile stored. Two things construct such a runtime:

- The `cf test` command builds a collector when the `CF_PATTERN_COVERAGE_DIR`
  environment variable is set (or the `--pattern-coverage-dir` flag is passed),
  constructs the runtime a test runs in with it, and writes one
  `*.pattern-coverage.lcov` file per test. A multi-user test gets a collector,
  a runtime, and a file per participant. This is the pattern unit path.
- The browser worker is constructed with one in the integration path (see
  below).

The variant is the runtime's setting, and not a single compile's. A compile can
be handed a collector of its own, which instruments that compile and writes its
closure under the instrumented variant. Everything else the runtime does with a
compiled closure names the variant from the runtime's setting: a piece load
does, and so does the copy of a closure into the space of a pattern
instantiated with `inSpace()`. So a compile instrumented on its own, in a
runtime with coverage off, writes a closure those paths do not find.

These properties of this mechanism are worth keeping in mind:

- The counters are statement based. A single statement that spans several lines
  marks its whole source range as run the moment the statement is reached. The
  number answers "did this statement run", not "was every line independently
  exercised".
- Coverage records that a line ran. It never records that a test checked the
  result of running that line. A test that drives a pattern through a flow
  without asserting anything still marks those lines covered.
- Handler bodies and derived expressions run only when a test drives them, and a
  pattern unit test can drive both. A JSX handler, inline or bound, compiles to a
  stream on the node's prop: a test walks the rendered tree to the node, reads
  the prop, and sends it an event. A derived expression such as `{count * 2}`
  runs when a test reads the node it builds. So UI raises the uncovered-line
  count only until a test drives it; write that test rather than taking an
  `ACCEPT_COVERAGE_DEBT` marker.
  [pattern-testing.md](../common/workflows/pattern-testing.md) shows how.

#### What a pattern test has to read

The last bullet generalizes past handlers and derived expressions. Almost every
line of a pattern outside a handler body runs when something reads the value the
pattern returns, and a pattern test that drives streams and compares scalars
reads hardly any of it. Three groups go uncovered that way, and one pattern test
can take all three.

The view is the first. A pattern's view helpers are ordinary functions, and
nothing calls one until something reads `[UI]`. Reaching for a node is what
builds the tree, so one assertion that walks to a node covers every helper the
tree called on the way there. `patterns/tools/test-support/vnode-helpers.ts`
holds the walk. Tie the assertion to something the file already claims rather
than to a node's bare existence:
`hasText(findNodeById(instance[UI], "gallery-count"), "16 total examples")`
states the rendered header against the count the same test asserts through
`totalExamples`, so a gallery that computed its count and rendered nothing
fails.

The returned record is the second. A `computed()` sitting in it runs when a
reader asks for that field, so `[NAME]` and any output the test never compares
against goes unrun. State those against the values the test's own actions put
there, which says the setter stream reached the cell the field reports.

A stream nobody sends to is the third. A handler the pattern exposes and no test
drives has a body that runs in neither path, so it sits at zero on every run
rather than moving between them. That is permanent debt rather than flap, and it
costs one more action apiece to clear.

`patterns/examples/cfc-spec-gallery/cfc-spec-gallery.test.tsx` is the worked example. It
reads its view, states its name and the four inputs it reports back out, and
drives every stream the gallery exposes, which takes the file from 385 of its
522 measured lines to all of them. Before that the integration path was the only
one covering the other 137, and
[the investigation record](../history/development/coverage-flake-cfc-spec-gallery-view-2026-09-01.md)
is what that cost the group on a run where that path's report went missing.

`CF_PATTERN_COVERAGE_DIR` names the directory the `*.pattern-coverage.lcov`
files are written to. The `cf test` command in
`runtime/cli/commands/test-command.ts` reads it directly. The browser
integration path does not run through `cf test`; there the integration harness
reads the same variable to decide whether to turn worker coverage on and where to
write the merged LCOV it pulls back from the browser (see "How the integration
suites collect authored-pattern coverage").

## How the two are scored

`base/ci/src/coverage-metrics.ts` scores LCOV reports against the repository's
`CoverageSources`, and `tasks/ci.ts coverage-metrics` runs it as a script over
this repository. It walks the tracked source files, which here are those under
the package directories `LAYOUT.md` names and under `tasks`, and counts, for
each file, how many lines no test covered. The top-level `scripts`
directory is left out, and so is an iframe pattern's `guest.js`: that file is
the bundle `deno bundle` writes from the `guest.ts` or `guest.tsx` beside it,
and the metric counts the source instead. [Testing an iframe
guest](#testing-an-iframe-guest) says how a test loads that source. A
`deno-web-test.config.ts` is left out as well, because it is the
configuration the browser test runner reads for a package's browser tests,
not source those tests exercise. The same
counting serves both readers:

- **The repository-wide figure** merges every report the full run's lanes wrote
  and rolls the counts up into `coverage-debt: <group> uncovered lines` metrics,
  for example `coverage-debt: patterns uncovered lines`, and a
  `workspace` total. `Status` measures it on a push with
  `tasks/ci.ts coverage-report`, and it is a trend: nothing fails on it.
- **A measured set's figure** reads only the reports that set's suite wrote for
  its member, and counts only that member's own source files. That is what the
  [measured-set gate](#the-measured-set-gate-and-accepting-debt) compares.

Authored pattern files under `patterns` are tracked source files, so
their uncovered lines count toward `coverage-debt: patterns`. Every
authored-pattern coverage stream feeds this one metric: the `pattern-unit`
suite's coverage (`TN:pattern-runtime`), the integration suites' coverage
(`TN:pattern-runtime-integration`), and the multi-runtime harness's coverage
(`TN:pattern-runtime-multi-runtime`) all join the merged report, and a line
covered by any of them counts covered. The accounting reads the test name only
to tell the instrumentation's records from those of Deno's coverage, which
carry none; [A file both producers
recorded](#a-file-both-producers-recorded) says why. It treats the
instrumentation's streams alike. They carry different names so that a reader
of a lane's reports can tell which path covered a line.

One detail of the accounting is worth knowing when reasoning about pattern
coverage. A file with no LCOV record has every tracked line counted as
uncovered, unless it compiles to no code at all or opts out of coverage — see [A
file that compiles to nothing is charged
nothing](#a-file-that-compiles-to-nothing-is-charged-nothing) and [A file that
opts out of coverage is charged
nothing](#a-file-that-opts-out-of-coverage-is-charged-nothing). A record that
names none of a file's lines says nothing about which of them ran, so it counts
as no record. A file with a record is scored against the lines that record
names. For a file measured by Deno's V8 coverage that is every executable line;
pattern instrumentation names only the statements it could instrument, so the
first record of a file only the instrumentation records both covers real lines
and drops the never-named lines out of the count. A file Deno's coverage also
records is scored against Deno's lines instead, as [A file both producers
recorded](#a-file-both-producers-recorded) describes.

Gaining a first record can therefore only *lower* a file's count, since the
record names a subset of the file's lines and the rest stop being counted. A
figure whose file gains one moves down, and a measured set's baseline settles at
a lower — and therefore stricter — bar rather than failing anything. A second
producer's record can raise the count, since Deno's coverage names executable
lines the instrumentation could not reach. The instrumented statements are also
the only lines this mechanism can speak to: a line the instrumentation cannot
reach is not a line a pattern test could cover.

### A file both producers recorded

A module that a Deno unit test imports and that a pattern also loads gets a
record from each producer, and the two name different lines of the same
statement. Deno's coverage names every line it counts as executable, run or
not, but leaves out a line holding only the end of a statement begun on an
earlier line, such as the closing `);` of a call written over three lines. The
pattern instrumentation names every line a statement spans, each with a count
taken from the statements that cover it.

So for a file that a record from Deno's coverage names, the lines scored are
the lines Deno's records name. Each of them is covered when a record from
either producer shows a hit on it. A line that only the instrumentation names
belongs to a statement whose first line Deno's coverage names, so that
statement is charged, or not, on Deno's lines rather than a second time on its
last line. `base/ci/src/lcov.ts` holds the rule, which makes the
repository-wide figure, the measured-set gate, and the combined report all
apply it. It tells the producers' records apart by their `TN:` line: Deno's
records carry no test name, and a record whose test name the repository's
`instrumented()` accepts is taken for an instrumenting producer's. A record
carrying any other name throws, since which lines it means cannot be known.
Every record the pattern instrumentation writes
carries `pattern-runtime`, alone or followed by a hyphen and the name of the
path that collected it, and the type of the runner's
`patternCoverageReportToLcov()` parameter admits no other name.

Take a `throw new RangeError(...)` on lines 278 to 280 of a module, closing
with `);` on line 280, which a Deno test runs and no pattern test reaches.
Deno's record names lines 278 and 279 as hit. The instrumentation's names lines
278, 279 and 280 with no hits. Lines 278 and 279 are covered, and line 280 is
not scored. Had no test run the throw, lines 278 and 279 would both be charged.
Had only a pattern test run it, the instrumentation's hits on lines 278 and 279
would cover them.

Deno's coverage also leaves out the lines that a `deno-coverage-ignore` comment,
or a `deno-coverage-ignore-start` and `deno-coverage-ignore-stop` pair, opts
out, so those lines are not scored for such a file either. A file that only the
instrumentation recorded is scored against the lines the instrumentation names.

### A file that compiles to nothing is charged nothing

Charging every tracked line of a file with no coverage record is how the metric
catches source that no test ever loaded. A second kind of file also has no
record: one holding only declarations — interfaces, type aliases, ambient
declarations — which compiles to an empty module. Such a file has no statement
to run, so a test that loads it executes nothing and Deno's coverage has nothing
to report. No test can cover a line of it, so the metric charges it nothing.

The metric tells the two apart by compiling each file it finds no record for,
and charges it only when something comes out. `tasks/executable-source.ts` runs
the file through the TypeScript compiler and reads the emitted JavaScript: a
file that emits no statement other than export declarations is charged
nothing, and every other file is charged its full tracked-line count. Which
constructs reach the output is the compiler's rule. An enum, a namespace holding
a value, and an import kept for its side effects all emit code. A type-only
import, a namespace holding only types, and a comment do not. An export
declaration does reach the output — `export * from "./a.ts"`,
`export { b } from "./b.ts"`, or the `export {}` the compiler adds to keep an
otherwise empty file a module — but it only binds names, and a module's
evaluation runs no step for it. So a file that only re-exports other modules is
charged nothing as well. The pattern instrumentation agrees: it skips export
declarations, so a pattern test that loads such a file leaves no record of it.
The compile
happens when the report is scored, once per file the report leaves out. A file
with a record never pays for it, because its record already says which of its
lines ran.

Such a file occasionally does get a record. A comment that survives into the
emitted output leaves Deno one line to report, and that line is hit the moment
the module loads, so the file contributes nothing either way.

The charge is all or nothing. The first line of runnable code added to such a
file charges the whole file, which is the bill a new module of that size runs
up. A file that gains code usually gains a coverage record with it, and that
brings the charge down to the lines no test reached. The full charge stands
only while nothing loads the file.

### A file that opts out of coverage is charged nothing

A `// deno-coverage-ignore-file` comment on a file's first line, or on the line
after its shebang, opts the file out of Deno's coverage: `deno coverage` leaves
it out of the report it writes, whether or not a test loaded it. The metric
reads the same line for a file the report has no record for, and charges such a
file nothing, so the comment means the same thing on a file no test can load as
on one a test did.

Those are the only lines Deno reads it from, ahead of every other comment and
pragma; the same comment anywhere later leaves the file in Deno's report and
charged by the metric. A `// @ts-check` or a `deno-lint-ignore-file` goes on the
line after it. Text may follow the directive after whitespace, which is the
place for the reason:

```text
// deno-coverage-ignore-file -- runs only in a browser, as inlined text
```

The comment is for a file Deno's coverage cannot measure. A notable case is a
source file that runs only in a browser, such as one imported as text and
inlined into a document a frame loads: no Deno-run test can load it, so no
test could pay its debt down, and the browser tests that do drive it report
into nothing this metric reads. A file a Deno test could load is not such a
file. Where its member carries a measured set, the measured-set gate is what
holds it to its tests.

### Testing an iframe guest

An iframe pattern's guest (`guest.ts` or `guest.tsx`) runs in the browser, but
a Deno test can load it as it is.
`patterns/tools/test-support/iframe-guest.ts` loads the guest's `guest.html`
into a simulated document, with any static assets the test supplies, installs
that document's globals, evaluates a fresh instance of the guest module against
it, and serves the guest the resources a test supplies through the host end of
the real bridge: in-memory cells, presence rooms and SQLite databases. The test
drives the document as a person would and reads back both the document and what
the guest wrote. Deno's coverage records the guest module like any other, so
the lines its tests run count as covered.
`patterns/examples/iframe-cursor-canvas/guest.test.ts` is the worked example.

A guest's writes cross the bridge, a message channel, before they reach a test's
cells, so a check that the guest wrote nothing waits for the page's `settled()`
first: checked straight after the event, it would pass whatever the guest did.
Engines the simulated document lacks, such as Web Audio, a canvas's drawing
context, or WebGL, are test doubles the test supplies through the page's
`globals` and `patchProperty()`. The tests of
`patterns/showcase/iframe-shared-tape-lab/` (Web Audio),
`iframe-ring-loops/` (a drawing context) and `iframe-orbital-salvage-yard/`
(WebGL) supply them.

### A local run under coverage runs every package

With `DENO_COVERAGE_DIR` set, `deno task test` runs every package even after
one fails, and still exits non-zero. So its profile holds a record for every
package, and the metric never reads a package as source no test loaded merely
because the run stopped early. Without the variable, it stops handing packages
to its workers as soon as one of them fails, lets the packages already running
finish, and names the packages it never started. A run with a failing test is
still short by whatever that test would have reached past the point it failed.
So read a local run's figures as exact only when every package passed. A lane
runs every unit it was given the same way, and a failure in one batch does not
stop the next.

## Coverage must not depend on the execution environment

Whether a line counts as covered must not depend on how fast the machine ran,
how the test files were distributed across lanes, or any other property of the
environment or configuration. A line that is covered on one run and uncovered on
the next is a defect in the tests. It is not noise for the gate or the trend to
absorb, and it is not something to wave through with an override.

So when you find a line whose coverage moves with the environment — a branch
guarded on elapsed wall-clock time, a line whose count changes when test files
are packed into lanes differently, a path that only some runs happen to take —
write a test that covers that line reliably on every run and under every
configuration. Extract the code into something a plain unit test can call
directly if that is what it takes: a unit test that constructs the input it
wants does not care how loaded the machine is or which lane it landed in.

The
[2026-07-28 investigation record](../history/development/coverage-ratchet-noise-2026-07-28.md)
works through two real instances, and describes how to localize a group-level
change down to the specific file and line so you know what to write a test for.

Before localizing, check that the group-level change is a measurement at all.
Two runs of different commits count different bodies of code, and a pull
request's runs measure the merge ref, which GitHub rebuilds whenever the base
branch moves. Compare only files whose content is identical between the two
commits, and read the counts per line rather than per group.

### Diagnostics that fire on wall-clock time

The slow-traverse report in `runtime/runner/src/traverse.ts` was one of those
instances. It logged a traversal's counters only when that traversal had taken
more than 100 milliseconds of real time, so it ran on a loaded machine and did
not run on an idle one. Thirty-nine lines moved with the load: the body of the
report, plus the two `MapSet` getters that nothing but the report called.
Several unrelated pull requests spent an `ACCEPT_COVERAGE_DEBT` marker on the
result.

Write such a diagnostic so that the elapsed time reaches it as a parameter,
rather than having the reporting code measure the time for itself. Put the
threshold comparison and the report together in a function that takes the
elapsed time, and call that function from the timed path every time, with no
condition around the call. That is what `maybeReportSlowTraverse()` does now.
Every line of the diagnostic then runs on every machine, and the clock decides
nothing except which way the comparison inside goes.

A test reaches the report by choosing the elapsed time. It can call the
function directly with a time over the threshold, or it can pin the clock the
timed path reads, which also proves that the path still reaches the
diagnostic. The `SchemaObjectTraverser slow-traverse reporting` cases in
`runtime/runner/test/traverse.test.ts` are the worked example of the second.
They replace `performance.now` — what `logger.timeStart` and `timeEnd` read —
for the length of one traversal, and advance it from a store read, because
`traverse()` is synchronous and a test cannot step a clock from outside a call
that never yields. That the traversal really did read the store is asserted, so
a traversal that stopped reading could not pass the test vacuously.

The fake clock that a package's test task preloads does not cover a branch like
this one, and cannot. It replaces `performance.now` with logical time, and
logical time moves only when a positive-delay timer fires. A synchronous call
arms no timers, so a span timed around synchronous work measures exactly zero:
under the runner package's preload, `elapsed > 100` is deterministically false
in every test in the package. The `clock.tick(ms)` control, which
`@commonfabric/test-support/fake-clock` exports, is asynchronous and advances
nothing until it is awaited, so there is no way to move logical time
from inside a synchronous call either. A test that wants a chosen elapsed time
therefore replaces `performance.now` outright, saving and restoring it rather
than assuming it is the native one, since the preload already owns that
property. That is also why the movement was collected by the
pattern integration suites rather than by `runner-unit`: their coverage comes
from a browser worker, which a Deno `--preload` never reaches.

Leaving the threshold comparison behind at the call site does not reduce the
movement to nothing. The lines inside a guard are covered only on a run that
took the branch, so a call site of the form
`if (elapsed > SLOW_TRAVERSE_MS) report(...)` keeps its reporting line moving
from one run to the next, and one line of movement moves a count exactly as
thirty-nine did. Do not reason from what the `if` line itself reports either.
That count is a projection of V8's block ranges onto lines: it differs between
the one-line and the braced form of the same guard, and the attribution can
change across Deno releases. A braced guard's line can receive the condition's
own count even when its body never ran. See
[deno coverage: one-line guard reported uncovered when its branch is not taken](deno-coverage-guard-line-artifact.md).

### Paths reached only when something happens twice

A second common shape is a line that runs only on the second occurrence of
something within one process: a cache that is populated the second time it is
asked, a guard that turns away a duplicate, a retry that only a second failure
reaches. Whether a suite produces that second occurrence is often decided by
scheduling rather than by anything a test asserts, so the line is covered on
some runs and not on others.

Write a test that produces the second occurrence itself rather than one that
performs an operation and hopes the suite repeats it. The
`records one violation for an action caught twice` case in
`runtime/runner/test/scheduler-pull-idempotency.test.ts` is the worked
example. It reaches the deduplication guard in `runIdempotencyRecheck()` by
running one action twice over an input it moves, and it distinguishes a
deduplicated second detection from a single detection by having the action
write an incrementing count, so the recorded violation says which detection it
came from.

An assertion that only counts the outcome would pass either way and would leave
the line's coverage exactly as environment-dependent as it was.
[The August 2026 record](../history/development/coverage-flake-idempotency-dedup-2026-08-12.md)
follows one such line from a group-level `+2` down to the guard and the test.

### Rejection paths reached only when two writes race

The third shape is a branch that runs only when one write lands on a base
another write already changed: a merge that finds the key it removes already
gone, a precondition only a loser fails, a replay that has to drop a layer. The
surrounding code runs constantly. What decides whether the branch runs is the
order frames arrive in, which nothing in an integration suite asserts, so the
line is covered on some runs and not on others.

Reaching such a line does not take a race, and that is the way out of it. What
the branch responds to is the value the operation was handed, so a test that
constructs that value reaches the branch directly. `applyPatch()` is a pure
function over a value tree: its `missing object key` rejection, which the
client's pending-layer replay reaches when a `remove` names a key a winning
writer already dropped, is one call over a base object without the key.
`runtime/memory/test/v2-patch-errors.test.ts` is the worked example, and it
states one case per rejection the module raises rather than only the line that
moved — a sibling branch in the same file is the next one to flap.
[The investigation record](../history/development/coverage-flake-patch-remove-missing-key-2026-08-17.md)
follows that line from a group-level `+2` down to the two integration hits that
covered it in one run and not the next.

What the second party holds need not be a write. A lease another holder has
puts a branch in the same position: the server executor's `activate()`
reports `lease-unavailable` and returns `false` only when the space's execution
lease is already held, and the host arm that unregisters the refused space runs
only behind that. Nothing in the suite asks for a rival holder, so both were
reached when one case's park happened to chain a re-activation while the rival
holder it had installed for a different purpose still stood. The way out is the
same one: a lease is an entry in the memory server's map, so a test acquires it
under another holder and calls `activate()`. The
cases are in `runtime/runner/test/executor-space-server.test.ts` and
`runtime/runner/test/executor-serving-loop.test.ts`, and
[their investigation record](../history/development/coverage-flake-executor-contention-paths-2026-08-26.md)
follows ten lines across three files from a group-level `+10` down to the two
shards that reached them.

### Failure reports reached only when the operation fails

A fourth shape is the branch that reports a failure: the `if (error)` arm of an
asynchronous recovery, the log line that says a write was refused. The recovery
around it runs on every resume, and the report inside it runs only when the
write underneath fails. No test asks for that write to fail, so whether the line
is covered comes down to whether some suite, somewhere in the run, happened to
tear a runtime down while one was in flight.

The list coordinators' resume-seed recovery was one of those. A coordinator
resuming against a result container with no durable value pulls the container
and, for a filter or a flatMap, seeds an empty array once the pull settles, and
it warns when either the pull or the seed fails. A map seeds nothing, since it
writes its container only when a reconcile succeeds, and an absent one is a map
that has failed. One workspace shard on one `main` run reached the seed's
warning three times; no other artifact in that run or the next reached it at
all.

Reaching such a branch takes a failing operation, not a failing environment, so
give the recovery its operation as a parameter.
`seedResultContainerWhenPullSettles()` in
`runtime/runner/src/builtins/list-result-container-seed.ts` takes the runtime,
the container, a predicate saying whether the coordinator still holds it, the
pull to wait on, and the logger to report through.
`runtime/runner/test/list-result-container-seed.test.ts` then hands it a pull
that rejects and a runtime whose commits are refused. Each failure case asserts
the message key and the error carried with it, so a report that changed which
failure it named fails rather than staying green on the line count.

A guard reached only on a retry takes the same treatment. `editWithRetry()`
runs its action synchronously on the first attempt, so a liveness check inside
the action reads as unable to disagree with the one the caller just made — and
as a dead line. It is not: a retryable rejection is followed by an `await` of
the conflict's catch-up gate and then a fresh call that runs the action again.
A test reaches it by refusing the first commit with a `ConflictError` whose
`readyToRetry` gate flips the liveness answer, and asserts the commit count so
that a version which stopped retrying fails rather than passing vacuously.

Extracting it also settled where the branch lives. The same recovery had been
written out three times, once each in `map.ts`, `filter.ts` and `flatmap.ts`, so
one failure report was three separate branches waiting to flap, and two of them
had never been covered on any run.
[The investigation record](../history/development/coverage-flake-list-resume-seed-2026-08-20.md)
follows the five lines from the group-level `+3` down to the single artifact
that covered them.

The fetch builtins' completion writeback is the same shape with nothing to
extract. `tryWriteResult()` already takes the runtime it commits through, and
so does `startFetch()`, so a test that hands either one a runtime whose commits
are refused reaches both the arm that carries the refusal back and the throw
that converts it. `runtime/runner/test/fetch-writeback.test.ts` states the
function's three outcomes, because the two that do not write are distinct for
the caller — inputs that moved mean the request was superseded and is done,
while a refused commit means the claim is still pending and only this response
could have completed it — and then drives `fetchJson` end to end against a held
response with the writeback's commit refused.

Refusing ONE commit inside a real run takes a way to say which one, and
position is the wrong way to say it: what sits between the response and the
writeback is scheduling, which is the thing being taken out of the answer.
Name the transaction by what it writes instead. The completion writeback is the
transaction that carries the response into the builtin's result document, which
`getTransactionWriteAttempts()` reports at commit time; the error writeback that
follows it only clears a result that is already absent, which records no write
of that document at all. Asking for the one commit that writes it therefore
lands the refusal on the completion write and on nothing else, however the run
is scheduled. A case that wants both refused names a document both of them do
write — the claim they each release — rather than refusing every commit from
the response onward, which would count whatever else the scheduler opened in
the same window. Count the transactions the name matched, past the number
refused rather than capped at it, and state that count: a run that produced
another matching transaction then fails on the count instead of quietly leaving
it to commit.
[The investigation record](../history/development/coverage-flake-fetch-writeback-refusal-2026-08-24.md)
follows those five lines from the group-level `+5` down to the single artifact
that covered them, and to the sibling rethrow that no artifact in either run
covered.

### Branches reached only when a batch carries unrelated work

A fifth shape is the branch that handles what a failure did not touch: the
skip for the entry a bulk operation leaves alone, the arm that keeps the
survivors of a partial failure moving. Whether the branch runs is decided by
what else was in the batch when the failure landed, and that is assembled by
scheduling rather than named by any test.

The server executor's wave withdrawal is one of those. When a foreign space's
co-hosted engine cannot be resolved, `commitWave()` in
`runtime/runner/src/executor/wave.ts` walks the wave's contributions and
withdraws the ones that sealed into that space — an event handler requeues, a
derivation drops — while everything else commits. Reaching the skip that lets
everything else through takes a wave holding both a contribution that crossed
into the failed space and one that did not. An end-to-end test can provoke the
first; the second is whatever the serving loop had sealed by then. The loop was
entered by exactly one artifact in each of two consecutive runs, and it saw two
contributions on one and one on the other.

Assemble the batch in the test rather than provoking one. `WaveAccumulator`
takes its space, lease and replica lookup as arguments and exposes
`failForeignSpace()` as a method, so a test seals the contributions it wants,
fails a space, and commits, with nothing else deciding what the wave holds. The
`an unresolvable foreign space withdraws exactly its own crossings` case in
`runtime/runner/test/executor-wave.test.ts` puts one contribution of each kind
in the wave and asserts the disposition of each, so a version that withdrew the
bystander with the crossings fails rather than staying green on the line count.
State all the arms in the one case rather than only the arm that moved. The
derivation drop arm beside this flapping skip had never been covered on any
run, and it comes for free once the wave is built by hand — whereas a case
written for the skip alone leaves it exactly where it was, and a second case
added for it later would set up the same wave twice.
[The investigation record](../history/development/coverage-flake-foreign-space-withdrawal-2026-08-26.md)
follows the single line from the group-level `+1` down to the one artifact that
covered it, and to the two arms neither run reached.

### Branches reached only when the operating system got there first

A sixth shape is the arm that copes with something outside the process having
already gone: a signal sent to a child that has exited, a write to a pipe the
far end has closed. The operation around it runs on every teardown. Whether the
arm runs is decided by how the kernel's notification interleaved with the work
the code was doing, which no test orders and no assertion mentions.

Stopping a spawned child is the worked example. `Deno.ChildProcess` waits for
its child from the moment it is spawned, and `kill()` throws
`TypeError: Child process has already terminated` once that wait has resolved,
whether or not anyone read `status`. So the `catch` beside a `kill()` runs when
the child exited far enough ahead of the stop for the runtime to have reaped it,
and a driver that asks its child to exit and then stops it produces that
ordering on some runs and not on others.

The state is constructible in isolation — spawn a child, await its status, and
`kill()` throws every time — but not where the branch sits. A driver owns the
child it spawned and takes it down itself, so a test driving the driver has no
argument it can pass to ask for one order or the other. What it can construct is
the thing the branch responds to, which is what `kill()` does when it is called.
Give the signal a function of its own, taking only the part of the child it
touches — `Pick<Deno.ChildProcess, "kill">` is the whole of it — and both arms
are reached by passing an object whose `kill()` returns and one whose `kill()`
throws. Prefer such a stand-in to a real reaped child even though one can be
had, because it lets the case say which signal was sent, which a process that is
already gone cannot show, and because it spawns nothing.
`terminateChildProcess()` in
`connectors/agents/connector/src/child-process.ts` is that function,
and the cases beside it in
`connectors/agents/connector/test/child-process.test.ts` assert that
the running child was sent `SIGTERM` and that the reaped one was asked at all,
so a version that stopped sending it fails rather than staying green on the
line count.

Extracting it settled where the branch lives, as it did for the list
coordinators above. The same arm had been written out three times over, once at
each place in that package that takes down a child it spawned, so one branch was
three waiting to flap — and two of the three had never been covered on any run.
Extract the signal alone rather than the whole teardown: what those three shared
was the arm, and each of them waits for the process to go in a different way.
[The investigation record](../history/development/coverage-flake-child-already-exited-2026-09-11.md)
follows the single line from the group-level `+1` down to the one call in
twenty-seven that covered it.

Ask what stops the child before giving its signal a function of its own, since
a signal that is not needed goes rather than becoming testable. A child that
ends on a failed write to a pipe this process owns is stopped by closing that
pipe — which is a property of that child, held by the ones that write their
output and die on `SIGPIPE`, and not by one that ignores a failed write or has
handed the write end to a child of its own. `nearestOnBranch()` in
`base/ci/src/coverage-gate.ts` reads `git rev-list` until the commit it was asked
about appears, and leaving the loop that reads it cancels the stream, so git
ends at its next write and `await child.status` reaps it. Its own
[investigation record](../history/development/coverage-flake-gate-git-walk-2026-09-17.md)
has the measurements, and the case that covers a walk stopping while git still
has output to write.

### A line two callbacks share

A seventh shape is not a branch only some runs take. Both arms run on every
run. What moves is whether one measurement ran both of them.

Two callbacks passed one after another to the same call share a line. An
uncalled function's range reaches past its own text, so the line where one
callback ends and the next begins is reported uncovered unless both callbacks
ran in the measurement being read.
[deno coverage: one-line guard reported uncovered when its branch is not taken](deno-coverage-guard-line-artifact.md)
holds the mechanics and a reproduction, under "A line two adjacent callbacks
share".

The coverage readers merge the reports a run's lanes upload by adding each
line's counts together, so a line one lane reaches is covered however many lanes
missed it. A shared line is not settled that way. It needs one report in which
both callbacks ran. Which test files a report holds is decided by how
`base/ci/src/ci-lane.ts` packs tests into lanes, and that packing changes from run to
run. Nothing asserts that packing: it places
each test by its measured cost, so one new file, or one test that got slower,
moves whatever lands after it.

Any two adjacent callback arguments sit in this position. The pair that
produced it here is a request's two endings — the work to start once the
request commits, and the ending for a request refused before it starts — which
is the shape of each `enqueuePostCommitLLMWork()` call in
`runtime/runner/src/builtins/llm.ts` and of the served compile path in
`runtime/runner/src/builtins/compile-and-run.ts`. Neither file is where the
shape comes from, so a search for it goes by the call sites rather than by what
they call.

Give the second callback a name of its own, declared above the call. Each
function's lines are then its own — covered wherever that function runs — and
no line needs two arms in one measurement. That is what `announce` and
`reportCreated` in `compileAndRun()` are, and what `settleRefused` is at three
of the `enqueuePostCommitLLMWork()` calls; where the callback only forwards
to a function already in hand, pass that function instead, as the direct
`generateObject` path passes `settleAbandoned`.

Driving both arms from one test file settles the count as well, since a file is
what the packer moves. Prefer the name: nothing keeps two cases in one file, and
the next person to split an 800-line test suite has no way to know that a count
depends on it. [The investigation
record](../history/development/coverage-flake-shared-callback-line-2026-09-16.md)
follows three such lines down to the shards that held the arms apart.

### Checks the layer below already makes

Not every line that moves deserves a test. Sometimes a line decides nothing:
every observable consequence is the same whether it is there or not, because
the code it calls makes the same check on its own. Opening a remote memory
session had three abort checks, one before connecting, one after connecting,
and one after mounting. The memory client refuses an aborted signal on entry to
both the connect and the mount, raising the signal's own reason, which the
caller's own catch clause converts exactly as its own check would. Only the
third check decides anything: an abort landing after the mount resolves has
already shut the client, and without the check the method would hand that dead
client back.

A test cannot distinguish such a line, which is exactly what makes it a
problem: any test written for it passes with the line deleted, so it protects
nothing and satisfies the tool. Delete the line instead, and write the test
that states what the surviving code does at that point. That test is what makes
the deletion safe — the check now lives one layer down, and the test fails if
that layer stops making it.

Reachability is not the test here. Both removed checks were reached in CI, on
the runs where an abort happened to land in the microtask between one library
call returning and the next line running. What decides the question is whether
any input tells the two versions apart.

### A branch only some of the corpus reaches

`base/ts-transformers` and `base/schema-generator` move for a reason of
their own: their unit suites never reach parts of the analyzer and the
formatters. What reaches them is the pattern integration suites, compiling
whatever the pattern corpus happens to contain, in whichever lane the pattern
landed in. So a branch for a language construct the corpus uses rarely — a
`Stream<T>` parameter, a numeric literal type node, the bare `object` type — is
covered when a lane happened to compile the one pattern that uses it, and
uncovered otherwise. The report carrying the line comes from a different lane
from one run to the next.

These take a unit test, not a pattern. Both packages have `*-flap-coverage`
test files that build the type or the source they need and call the analyzer or
the generator directly:
`base/ts-transformers/test/policy/capability-analysis-flap-coverage.test.ts`
and `base/schema-generator/test/schema-generator-flap-coverage.test.ts`.
Each case asserts what the branch produces — that a stream argument is
recorded opaque while a writable argument is recorded read and written, that a
numeric literal emits a number rather than the string the node carries — so a
branch that changed what it produced would fail rather than stay green on the
line count.

### A fact the checkout supplies

A line can also sit behind a fact the code reads from the machine it is running
on: the branch the checkout is on, the platform, whether some tool is installed.
`base/ci/src/test-records-local.ts` stamps a local test run with the branch, and
records one only when git names one. Continuous integration builds a pull
request from a detached merge commit, where `git branch --show-current` prints
nothing, so the arm that records a branch ran on a developer's machine and not
in continuous integration. Its coverage then came from whatever else in the run
happened to build a context, which is what made it move.

A test that creates a scratch repository on a named branch does reach the arm,
and asserting that git's answer reaches the context is worth doing. It does
not settle the coverage, though, because it buys the line with a subprocess:
the line is covered where git is installed, behaves as the test expects, and
is allowed to run, and not elsewhere.

Separate reading the facts from deciding what they mean. `buildLocalContext()`
asks git for the commit, the branch and the status, and hands the three answers
to `composeLocalContext()`, which turns them into the context. Reaching the arm
that records a branch is then a matter of saying what git said, so a unit test
states the facts and asserts the context they compose into.
`base/ci/src/test-records-local-flap-coverage.test.ts` holds one case per arm: a
branch git named, the empty string a detached checkout produces, and the absent
answer a directory outside a repository produces. Nothing in that file runs a
subprocess or reads the surrounding checkout, so every arm runs on every
machine.

### Modules a subprocess loads from V8's code cache

A Deno process that a test starts inherits `DENO_COVERAGE_DIR` and writes a
profile of its own. When that process loads a module from V8's code cache,
which Deno keeps in its cache directory, V8 reports the module's top-level code
as one range with a single count. Every line of that code then reads as
covered, including a branch that never ran. A script that ends with
`if (import.meta.main) { await main(Deno.args); }`, run by a test that expects
that call to throw, never reaches the closing brace, and the brace counts as
covered only when the script was loaded from the code cache. Writing the guard
on one line, as `tasks/build-binaries.ts` does with
`if (import.meta.main) await runBuildBinaries(Deno.args);`, leaves no line that
only a call that returns reaches.

`deno run` writes a module into the code cache the first time it compiles it,
so within one lane a process that runs a module after another process has run it
reads it from there. Which process that is can depend on which of two tests
running at the same time starts first. A code cache carried over from an earlier
run adds a dependence on history as well, because it holds only modules
unchanged since it was saved: a pull request that edits a module loses coverage
of its top-level branches that `main` was reporting. The `📦 Cache Deno dependencies` step in
`.github/actions/deno-setup/action.yml` leaves the code cache out of what it
saves, and `tasks/deno-setup-action.test.ts` holds it to that.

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
  rules in [How the two are scored](#how-the-two-are-scored). A gate the score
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
ACCEPT_COVERAGE_DEBT: runtime/memory +12 lines
```

The marker names a workspace member that some measured set scores, at whatever
depth the workspace puts it — `connectors/github/connector` as well as
`runtime/memory` — and accepts the rise for every measured set over that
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
for, or only a record that names none of its lines. [How the two are
scored](#how-the-two-are-scored) says what such a file is charged. The counts of
a group's files add up to that group's total. `--under` limits the listing to
the files at or below one repository-relative path, such as
`--under=runtime/memory`. A path holding no tracked source file is an error.

`--lcov` reads an LCOV file in place of `--profile-dir`. One such file is the
[combined report](#a-combined-report-for-ides) of a `main` commit, which gives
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
  --by-file --under=runtime/memory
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

Setup can change what a run's tests reach with nothing about the tests
changed, and a trend that took such a run's figure beside an ordinary run's
would show a movement the next ordinary run takes back. A capability whose setup
can do that says so when it opens: its `open()` may return `incomparable`, a
word saying why the coverage measured under it cannot be compared with that of a
run that found it as most runs do (`OpenCapability` in
`base/ci/src/ci-capabilities.ts`). The lane collects what its capabilities said,
and `writeIncomparable()` in `base/ci/src/ci-lane.ts` writes one
`<capability>: <why>` line for each to `coverage-incomparable.txt` at the top of
the lane's report directory, where the lane's coverage artifact carries it. A
lane told `--partial`, a push's lane of a platform run whole only nightly,
measures nothing. It writes a line naming the platform too, since the
repository-wide figure then lacks the coverage that platform has where it runs
whole. A lane that ran its share whole and none of whose capabilities said
anything writes no such file.

`tasks/ci.ts coverage-report` marks the run's coverage measurements `cold` when any
lane's artifact holds that file, and not otherwise. The dashboard's
repository-wide trend leaves such a run out, and the report a `main` run posts
compares it only with another such run.

In this repository the capability that reports it is `compile-cache`, in
`tasks/ci-capabilities.ts`. The pattern suites open a pattern compile byte cache, which the lane job
restores from `.ci-cache/compile` under a key that names the compiler
fingerprint. A change that moves the fingerprint runs cold: every pattern
compiles from scratch. A cold run covers compile branches that only execute on a
cold cache, which lowers its uncovered-line count with nothing about the tests
changed, so a trend that took a cold run's figure beside a warm one's would show
a drop the next warm run takes back.

The pattern-integration process owns one shared cache in
`patterns/integration/pieces-controller.ts`. Its controller helper, the
capability-gate controller, and the serving loop the multi-runtime harness hosts
on the test's thread all inject that cache into every runtime they create. A
custom runtime in this suite must do the same. A serving loop that
`SERVER_EXECUTION_WORKER` puts in workers cannot, since a worker takes no
closure: each worker's runtimes share a cache that worker builds for itself,
which holds only what that worker compiled. Setting
`CF_COMPILE_CACHE_FILE` only tells the test-support cache where to persist its
bytes; a runtime uses those bytes only when it receives the cache through its
`moduleByteCache` option.

The capability asks whether the cache file (`COMPILE_CACHE_FILE` in
`tasks/ci-capabilities.ts`) exists when it opens, which is before the lane's
first batch runs, because the first pattern a batch compiles writes the file
whatever the cache held. It reports `incomparable: "cold"` where the file is
absent, and nothing where it exists. A file that exists reads as warm.
That is sound only while the workflow keys the lanes' cache, and every restore
key for it, on the compiler fingerprint. A file restored from a run of another
compiler holds no bytes this one can use, and would read as warm all the same.
A partial hit through the restore prefix counts as warm, since the prefix
carries the fingerprint too.

## A combined report for IDEs

The lanes' coverage artifacts feed a second consumer. On `main`, the
`attest-binaries` job downloads every `lane-coverage-*` artifact, runs
`tasks/combine-coverage-lcov.ts` to merge them into one LCOV file, and uploads
that file to the build-artifacts bucket next to the release tarball. The point
is to give someone working in an IDE a single file that shows coverage for the
whole repository, instead of one fragment per lane.

Each lane writes its fragments with repository-relative source paths, rewriting
the absolute paths `deno coverage` and the pattern instrumentation record once
it has finished converting. The fragments therefore map onto any checkout: the
`Status` job, which reads them from a different directory than the one the lane
ran from, and an IDE with a local checkout. The merge combines the records for
the same source file into one, with the per-line hit counts added together, so a
file exercised by several lanes is reported once with its combined coverage. It
keeps the lines the metric scores, by the rule in [A file both producers
recorded](#a-file-both-producers-recorded), so the combined report scores the
same as the lanes' reports it came from. A merged record that took in one of
Deno's carries no test name, since the lines it names are Deno's.

The merged file carries line coverage only. LCOV identifies a function by its
name, and `deno coverage --lcov` can emit several functions with the same name
in one file (a free function and a method, for example), so function and branch
records cannot be merged back together reliably from the fragments alone. Line
coverage is what an IDE uses to color the gutter, which is what this file is
for.

To download the report for a given commit:

```
gsutil cp gs://commontools-build-artifacts/workspace-artifacts/labs-<commit-sha>.lcov .
```

## Which suite collects which coverage

A run that collects coverage has each lane measure the suites it runs. The full
run on `main` measures every suite, both server-execution arms of each included,
because the baselines and the repository-wide trend both come out of it. A pull
request measures only the members of the measured sets whose gates its plan
chose, and runs everything else with coverage off, since a profile no gate
judges is time spent on something nothing reads. The lane hands a measured batch
a coverage directory of its suite's own. A suite whose runner is `deno test`
over files writes one directory under it per workspace member, so that what one
member's tests reached is converted on its own. `pattern-unit` and
`pattern-reload` write one directory named for the suite.

Runtime (V8) coverage comes from every suite whose runner is `deno test` over
files, and from `pattern-unit` and `pattern-reload`. The suites that run the
command line's integration scripts, `cli-core` and `cli-fuse`, collect none, and
neither do the repository gates. Authored-pattern coverage comes from three
suites, which the topology declares:

| Suite | Runtime (V8) coverage | Authored-pattern coverage |
| --- | --- | --- |
| `pattern-unit` | yes | yes (`cf test` with `CF_PATTERN_COVERAGE_DIR`) |
| `pattern-integration`, the arm with server execution off | yes | yes (browser worker collector) |
| `pattern-reload` | yes | yes (browser worker collector) |

A suite whose runner writes LCOV reports of its own names the environment
variable the runner reads the directory for them from, and the lane
(`base/ci/src/ci-lane.ts`) hands each measured batch of such a suite the
directory its V8 profiles go in through that variable too. The three pattern
suites name `CF_PATTERN_COVERAGE_DIR`, each where its command is built in
`tasks/test-topology/patterns.ts`: `pattern-integration` as the `lcovVariable`
of `fileSuite()` and `pattern-unit` as that of `pathSuite()` (both in
`base/ci/src/test-topology/suite.ts`), and `pattern-reload`, whose command
that file builds itself, by setting the variable beside `DENO_COVERAGE_DIR`.
When the lane converts the profiles it joins the reports written there to what
they convert to, naming files relative to the checkout; a report that cannot
be read, or that names a source file other than one the checkout holds, by its
path inside the checkout or relative to it, fails the lane, naming the report
and the line, once the lane has said everything else it says. A lane that
converts nothing, because it was told to stop or threw, still leaves each such
report, its paths made relative the same way, under `lcov/runner/` in its
coverage directory, where the repository-wide figure reads it and no measured
set is scored from it. The pattern suites declare no measured set, so only the
full run measures them, and their reports reach the repository-wide figure
alone.

The pattern unit suite runs each `patterns/**/*.test.tsx` file through
`cf test` in-process. The two integration suites run browser-driven `deno test`
files against a running Toolshed server. Both kinds of authored-pattern coverage
feed the same `coverage-debt: patterns` figure.

The pattern integration suite runs in two server-execution arms, and only the
arm with the flag off collects authored-pattern coverage. The instrumentation
records what the browser's runtime worker compiles, which is the whole of what
ran only where that worker is the sole compiler; the arm with server execution
on has a second compiler on the server. The arm with it off measures the same
pattern files, so nothing goes unmeasured. Both arms collect runtime coverage.

The compile byte cache is available to `cf test` through
`CF_COMPILE_CACHE_FILE`. Coverage and non-coverage compiles use different cache
keys. Coverage cache entries also carry the spans registered during the
transform, so a restored coverage compile can rebuild the current collector
before the cached module bytes run. With both `CF_PATTERN_COVERAGE_DIR` and
`CF_COMPILE_CACHE_FILE` set, a run reuses coverage-transformed module bytes
between runs without mixing them with ordinary compiled bytes.

With that file set, the pattern-test orchestrator in `tasks/integration.ts`
fills it before any test runs. It sorts the files it was given by path, cuts
them into runs of neighbors of about a fifth of the list each, never across a
program root, and hands each run to a `cf test --compile-only` process, five at
a time; each compiles its files' programs and runs nothing. Files that sit
together share most of their modules, so each run compiles those once, and the
test processes that follow, one at a time, start from a full cache. A `cf test`
process seeds from the file as it starts, so the time recorded for a file does
not include compiling its program, unless the run holding that file failed to
compile, in which case its own process compiles it. The compile-only process
writes no coverage, since nothing ran.

The persistent cell cache stores each module's span list as one JSON string.
This keeps reporting metadata in one value instead of expanding every span
object into its own derived storage records. Coverage caches use the
`pattern-coverage` variant. The cell-cache reader accepts only the JSON string
representation. A covered closure without valid JSON spans is treated as a
cache miss, recompiled from source, and written back in the scalar format.

The runner remembers persisted closures for the lifetime of the runner session.
Each entry is identified by its space, cache variant, entry identity, and
complete module identity set. It skips another persistence operation for the
same closure. Concurrent requests for the same closure share one persistence
operation.

## How the integration suites collect authored-pattern coverage

For these suites coverage is switched on by the harness rather than by
`cf test`, so the worker never reads `CF_PATTERN_COVERAGE_DIR`. In an
integration test the pattern's event handlers run in the browser's runtime Web
Worker, and that worker is constructed with `RuntimeOptions.patternCoverage` on
— a `patternCoverage` flag on the worker's `InitializationData`, which the
integration harness sets when `CF_PATTERN_COVERAGE_DIR` is present. Every compile
the worker performs is then instrumented, including the piece-load path through
the content-addressed cell cache, whose instrumented variant is keyed apart from
the ordinary one so the worker never runs uninstrumented bytes.

Keying the variants apart means a piece an ordinary realm authored has no
instrumented closure to warm-load. That resume falls back to cold recovery — a
recompile from the stored source closure, which the runtime instruments like any
other compile — so the resumed piece reports coverage for the handlers it runs
rather than reporting nothing. The recovery writes its instrumented bodies back
under the coverage variant, so later coverage-on sessions warm-load them instead
of recompiling.

The cache-key split has a consequence for the test process too. In a
browser-driven test that process runs a pieces controller
(`initializePiecesController`) that creates the space's pieces. When the run
collects coverage, the controller has to collect it too — and this matters beyond
its own coverage.

Here is why. A coverage-on browser reads the instrumented cache variant. An
uninstrumented controller writes the ordinary one. So if the controller does not
instrument, every browser misses what the controller wrote and compiles each
pattern from scratch for itself. That includes the space-root default pattern,
which `ensureDefaultPattern` exists to compile exactly once. Each of those
compiles is synchronous, so it wedges the worker's event loop and stalls
unrelated IPC — the "second-boot slow window" the lunch-poll vote test describes.
With the controller uninstrumented, that test ran for 16 minutes and never
rendered its UI. Once it instruments, the test passes in 7 seconds.

A new browser-driven suite that creates its pieces some other way should expect
the same trap.

An integration test with no browser at all, whose pattern code runs only in
runtimes it constructs itself, collects the same way: it hands each runtime
`patternCoverageCollector()` as its `patternCoverage` option. No page dump
writes that collector out, so the test calls `writeProcessPatternCoverage()`
once it has disposed its runtimes. `patterns/integration/fabrifile-store.test.ts`
is the worked example.

Getting the hits back out crosses two boundaries: the worker's and the browser's.
`PatternCoverageCollector.toData()` and `ingest()` give the spans and hit counts a
plain-JSON form. The worker exposes them over the RuntimeClient IPC
(`GetPatternCoverage`), and the harness pulls them with `page.evaluate` — one
batched dump per runtime, not a per-hit round trip. Every realm runs the same
instrumented bytes, so the fileName-plus-span-id keys line up: a realm that only
warm-loaded already-instrumented bytes reports hits that merge cleanly against
the realm that compiled them and holds the spans. The harness merges the realms'
hits and writes a `*.pattern-coverage.lcov` tagged
`TN:pattern-runtime-integration` into `CF_PATTERN_COVERAGE_DIR`. Every
producer, this harness, the multi-runtime harness and `cf test` alike, writes
through `writePatternCoverageLcov()` (`runtime/runner/src/pattern-coverage.ts`),
which is handed the root of the checkout and names only the files of it that
exist, by the lane's own rule for a runner's report (`isCheckoutFile()` in
`@commonfabric/ci/write-coverage-lcov`). The integration harnesses hand it the
directory above `patterns/` (`CHECKOUT_ROOT` in
`runtime/integration/pattern-coverage.ts`), and `cf test` its working
directory, which is where a lane runs it from. A `cf-mount/` record, which
names a mounted module by identity, is left out, and so is a record for any
other file, such as one that is not there or one outside the checkout, with a
warning naming the coverage lost; none of them matches a file any figure
counts.

### One report per test file, not one per batch

`deno test` runs each test file in its own isolate. A batch's files therefore
hold separate instances of the harness module, each with its own collector and
its own space, and each writes its own `*.pattern-coverage.lcov` under
`CF_PATTERN_COVERAGE_DIR`. A reader joins every `.lcov` it is given, so a
batch's coverage arriving in several files reads the same as one, and a report
is named apart from every other in the run for that reason.

The isolation runs the other way as well. A test file that runs its patterns
only through a pieces controller in the test process, with no page to dump from,
never reaches the write and contributes nothing — `all.test.ts` is the case in
the tree.

### The dump has to happen before the runtime is dropped

A worker's collector lives and dies with the runtime that built it. A shell
builds a new runtime whenever the page navigates and whenever its identity is
set — `shouldRecreateRuntime` compares the `Identity` object, and the integration
harness mints a fresh one from what crosses the page boundary — so one suite runs
through several runtimes, and every hit a dropped runtime holds is gone. A suite
that drives one page through two logins has two runtimes and two dumps to take:
one before the second navigation, and one before the harness disposes what that
navigation left. The pull happens in three places — before a login, before the
harness disposes a runtime, and on the page itself
(`Page.addBeforeUnloadHook`), which is what covers a reload and a page close as
well as a `goto`.

Taking only the last runtime's dump is what makes a line's coverage turn on the
environment, which the section above rules out. The lines at risk are the ones a
flow reaches late — a derived expression that runs when the view renders it, a
handler body that runs when the user gets that far. Whether the runtime holding
those hits is the one still standing at teardown depends on how the run was
timed and which lane the file landed in, and a line that drops out that way
moves the figure of whichever run happened to pack the file differently.

A dump that comes back empty-handed is reported, with one exception: a page that
never booted a runtime holds nothing, and is normal. A page that cannot be
reached at all, a runtime that does not answer the request, and a worker built
with no collector each name what was lost on the job's log. Coming back with
hits and no spans is not one of those — that is exactly what a realm that
warm-loaded somebody else's instrumented bytes reports, and those hits key
against the spans the compiling realm registered.

Integration coverage counts toward the `coverage-debt: patterns` figure
exactly like unit coverage, which means a broad end-to-end flow that runs a line
without asserting on it lowers the debt. That trade is deliberate. Crediting
integration coverage only in a separate, never-gated number would score whatever
an end-to-end flow reaches — a piece assembled across several patterns, a path
through the shell no unit test drives — as uncovered however well it is
exercised. Coverage does not measure verification either way (see the properties
under "Authored pattern code is measured by transformer instrumentation"), so a
unit test that asserts on what it ran remains the better test; the figure just
does not treat what an integration test covers as worthless.

A span's file name is whatever the realm that compiled it called the module, and
that arrives in two shapes. A pattern the controller resolved off disk is named
relative to the patterns root (`/lunch-poll/main.tsx`), because that is the root
the resolver was given. A pattern the worker fetched over HTTP is named by its URL
pathname (`/api/patterns/system/default-app/default-app.tsx`), because
Toolshed's pattern identity is computed over pathname-prefixed names. Stripping
the route prefix maps the second shape onto the first, and both then resolve
against the patterns root.

That rename runs when the report is written rather than as each realm reports,
because the realms do not all arrive the same way: the browser dumps are ingested,
but a runtime this process runs registers its spans into the shared collector
directly, as it compiles. Renaming on the way in silently covers only the first
kind. A record naming a file that is not in the checkout is the failure mode to
watch for — the metric matches records against the files it walked, so such a
record matches nothing and drops its coverage without complaining, which looks
exactly like a pattern nobody tested. Writing one warns.

## Known limitations and possible future work

- Integration coverage is not a reason to skip a unit test. A unit test can cover
  a handler body too (see the handler bullet above) and can assert on what the
  handler did, which coverage never checks. Integration coverage only removes the
  case where a line no unit test happens to drive would otherwise read as
  untested.

## Related documentation

- [TESTING.md](TESTING.md) — how to run the test suites whose execution this
  coverage is measured from.
- [CI_PERFORMANCE.md](CI_PERFORMANCE.md) — CI wall-time optimization policy.
- [One-line guard coverage artifact](deno-coverage-guard-line-artifact.md) —
  why V8 can report a one-line conditional guard as uncovered when its branch
  is not taken.
- [../common/workflows/pattern-testing.md](../common/workflows/pattern-testing.md)
  — writing the pattern unit tests that the `pattern-unit` suite runs through
  `cf test`, one source of authored-pattern coverage.
- [test-selection.md](test-selection.md#the-coverage-gate) — operating the
  measured-set coverage gate.
