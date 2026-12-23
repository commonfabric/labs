# Benchmarks

How the repository's `deno bench` files run in CI, where their results are
charted, and the constraints a bench file must satisfy for that tracking to
work.

## First verify the pattern users open

For Watershed, use the [published shell procedure](watershed-benchmarks.md)
to verify the onboarding links, installed plans, access and binary on the
host. Keep the [recorded measurements](../history/development/performance/2026-12-22-watershed/README.md)
separate by client, data and network.

Before timing a user interaction, follow the user-facing link to its installed
instance. Identify the deployed revision, pattern entry point and plan hash.
Trace the benchmark build to the same source and compare the installed plan
with the build manifest. A fresh instance can have a different lock and plan
hash. Account for that difference before attributing results to the deployment.
If the source or workload cannot be verified, label the measurement as a
synthetic workload and keep it out of user-facing comparisons.

For Watershed Topics, check [the board address](../../tasks/topics/board.ts)
and [the application](../../patterns/apps/topics/ui.tsx) against the
[benchmark fixture](../../runtime/client/scripts/bench-fixtures.ts). Use a
disposable board with a representative distribution of replies, links and
mentions. Check the selected heading and rendered replies when switching from
one open discussion to another. Record network latency separately. The Rust
Topics workload in CI measures engine operations. The
[fidelity board](../../base/pattern-language/topics/main.tsx) exercises a
separate layout, schema and set of controls. Keep its results separate from
the team board's timings.

For a full page load, start at navigation and end after a rendering frame
with a visible, hit-testable discussion in the sidebar. Record when the
key prompt appears, when the file input changes, when the initial snapshot
arrives and when the worker and WebAssembly finish loading. Measure a
fresh browser with automatic sign-in separately from a signed-in reload.
Report server startup and cache state. Count physical WebSockets, logical
session proofs and server description requests separately. Count only
serial exchanges when estimating the effect of network latency. For a
direct link with `first-view`, verify the address in the engine open message
and count client requests before the first pattern snapshot. Separate the
reader and writer counters in `CF_WORK_LOG`. SQLite result rows include
metadata queries, so use `hydration_rows` for collection hydration. Check
the first selection after startup for work moved off the opening path.

The generated Topics boards follow the shape of the team's board, measured on
2026-12-21: the spread of replies, links and mentions per topic, the lengths of
titles, bodies and replies, and how often words repeat. Their text is invented.
[The generator](../../runtime/client/bench/bench-generated-topics.ts) holds the
tables. Averages alone hide the cost of long discussions and of filing. When
you replace a table, rename `generatedShape` so that the new timings are not
compared with timings of the earlier shape. A snapshot may give each reply a
`sentAt` number. Replies are then submitted in that order, which decides what
heads the Activity list. `--topics-sizes 4800` generates a board of about the
team board's size.

Run a local demo client and wire smoke test with
`deno task bench-row-demos --suite topics --quick --no-record`. For a
comparison, pass the same public export with `--topics-snapshot FILE` and
record the dataset counts. Use `--with-rtt` to include a 50 ms browser run.
`--mbps 15` limits the download rate of the page's socket, so that the size of a
message costs time. Keep loopback, simulated latency and measurements on the deployed
site separate.

## Report the measured boundary

Record the revision, resolved runtime posture, machine and tool versions, fixture
size, and demanded outputs with the result. Report the observed sample count from
benchmark JSON; a requested iteration count is not necessarily the number of
samples the harness collects. Keep warmup and diagnostic invocations distinct
from the samples included in the reported timing statistic.

Name each timer's actual start and end. An explicit timer around an awaited
operation includes call setup and promise resumption that an internal timer may
exclude. Nested phase timers are not an additive decomposition of wall-clock
time. Collect read accounting separately with instrumentation disabled for timing;
stable read counts alone establish neither stable latency nor a speedup.

Use repeated interleaved arms and matched fresh fixtures for comparative latency
claims. For retention claims, warm the runtime and take repeated post-GC samples
that separate surviving state from setup garbage; one cold-runtime heap delta
cannot establish retained memory cost.

## The pipeline

The Benchmarks workflow (`.github/workflows/benchmarks.yml`) runs every four
hours and on manual dispatch. One job takes every timing on one machine, because
the report names one processor and carries one machine calibration. It keeps its
results for 90 days.

- The job runs `deno bench --json` over selected benchmarks in
  `base/collections`, `base/js-values` and `dashboard` on `ubuntu-32-core`. Its
  `bench-results` artifact contains JSON stdout and a copy of stderr.
  The key tile tracks cache hits and deep equality of dense object arrays.
- The job runs the
  [Topics workload](../../runtime/core/workloads/topics/README.md) in release
  mode, and `tasks/add-topics-engine-benchmarks.ts` adds 20 of its timings to the
  same report. They are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=topics%20engine`. Use these charts to see
  movements over weeks. A single run can differ much from the one before it with
  no code change, so they are not a check. The `compiled-row-bench-results`
  artifact contains `topics-figures.jsonl`, which has every timing with its
  rows, pages and syncs. Each run starts with metadata followed by the workload's
  measurements.
- The job then times the Topics page in Chrome, on a generated board of 4,800
  topics at a 28 ms round trip and 15 Mbit/s, and
  `tasks/add-topics-benchmarks.ts` adds six of its timings to the same report.
  They are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=topics%20page`. These times are mostly
  simulated network wait, so read them without the machine calibration. Opening
  and reloading the board use the demo client, not the web shell, so they leave
  out the time to load the shell's files. The benchmark starts the server anew
  for each sample. "Open the board in the demo client" is the first visit to that
  server and includes its first read of the board. The timing marked "server
  already running" is a second person's visit, and is the one to compare with a
  deployed server.

The dashboard reads only `bench-results`. The job saves its Rust dependencies in
a build cache for later runs.

## The nightly comparison of the Topics page

The Topics page timing workflow (`.github/workflows/topics-timing.yml`) times
`main` against a baseline commit every night, both on one machine, and writes a
table to the run's summary. `deno task bench-topics-guard` runs the same
comparison locally. It builds both versions, discards one run of each and times
each version twice. It compares each version's lowest time and lowest byte count.

`runtime/client/bench/topics-timing-baseline.json` names the baseline commit and
the limits: one for time, and a smaller one for the bytes an action moves over
the socket, which hardly vary between runs. The workflow only reports. Without
`--report-only`, the task repeats a comparison in which an action exceeds either
limit, and fails when the same action exceeds the same limit again. A run that
is cut off before the repeat ends does not succeed, but it leaves no finding, even
when the first comparison exceeded a limit.

It then searches for the cause. It builds and times versions between the baseline
and `main`, starting at the last version that passed, and halves the range each
time. The search ends at one commit, or when a version cannot be timed, or when
no time is left for another version, which takes about 25 minutes on the CI
machine. `--finding FILE` receives the slow actions with the commits that remain.

After a gain lands on `main`, move the baseline to that commit, so that a later
slowdown is measured from the faster version. Move it too when the generated
board changes, because the task refuses to compare different boards.

## Topics about slowdowns

The Benchmark Topic workflow (`.github/workflows/benchmark-topic.yml`) files a
Topic on the team board when a comparison on `main` finds an action slower than
the accepted version. The comparison fails and uploads an artifact named
`benchmark-finding`, which holds one file, `finding.json`. `findingSchema` in
`tasks/benchmark-topic.ts` defines its format. To report another comparison, add
the name of its workflow to the `workflow_run` trigger, and its path to the
condition of the `read` job.

The comparison's step that uploads the finding must be named
`📤 Upload the slowdowns for the Topic`, and be skipped only when no slowdown was
found. When a comparison does not succeed, has no artifact and did not skip that
step, the Benchmark Topic workflow fails, because a finding may be lost.

Each action has one Topic for each accepted version. While the action stays
slow, later runs add a comment only when a measure exceeds its limit for the first
time, or has grown by more than its limit again. They compare growth over the
accepted version and not timings, because each night runs on its own machine. Keep
the Topic's title and its table when you edit it, because the workflow finds the
Topic by its whole title and reads the reported growth from the table. The text
is also in the summary of the workflow's run. If a post fails, the public log
names the action, the kind of error and whether the board holds the change. It
withholds the error's text, which can quote the board. Errors from before the
board is contacted are printed in full.

A Topic does not follow an action that recovers. If the action slows again to a
level that the Topic already reports, no comment is added, and after one very slow
night only a slower one adds a comment. Move the accepted version after a fix,
so that the next slowdown gets a Topic of its own.

The posting job runs in the GitHub environment `team-board`, which only `main`
can use. It needs the secret `BOARD_SIGNING_SEED`, the 64 hex digits of a signing
key that belongs to CI, and the variable `TAILSCALE_CLIENT_ID`, the client ID of
a login to the private network. `tofu/tailnet` in `commonfabric/infra` defines
that login. If the key is lost, a new one works, because everyone can write to
the board.

To try the posting job, start the workflow by hand with the address of a test
board. It files a made-up finding there and refuses the team board.

## Constraints on bench files

**Stdout must stay pure JSON.** The workflow redirects all of stdout to
`results.json`. One stray line printed by any bench file corrupts the
artifact for every benchmark in the run, not just the offending file. A
validation step (`tasks/check-bench-report.ts`) fails the run when stdout
carried no report, a report that will not parse, or anything besides the
report, and when the report is missing what every tile needs of it: the
processor identity, a product measurement, the machine calibration, and each
of the key benchmarks. That last is a set rather than the whole report — a
product benchmark that stopped reporting passes it, and shows up as its own
series ending on the chart — and each of these shows up as a red run in the
Actions tab. What keeps a corrupt artifact off the charts is the dashboard
dropping one it cannot parse, rather than the run's color: a red run's
measurements are charted like any other run's. This applies to
module-scope code as well as bench bodies. Write diagnostics to stderr.
Use stable benchmark names so the dashboard can join runs.
Use `deno task bench-row-demos` for diagnostic fixtures. It loads the demo
client with a test identity. For the shipped shell, use the
[Watershed procedure](watershed-benchmarks.md).
See [the reference machine](compiled-row-reference-machine.md) and
[measurement targets](../specs/compiled-row-runtime/01-targets-and-measurement.md)
before comparing runs.
