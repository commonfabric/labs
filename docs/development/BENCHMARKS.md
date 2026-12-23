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

## Limits on the work of an action

`deno task work-limits` fails when a main action in Topics, FabriChat, Lunch
Poll or Home does more work than its limit in
[`work-limits.json`](../../runtime/client/bench/work-limits.json). CI runs it
on each pull request that changes the server, the compiler, one of those apps
or the check's own files.

[The script](../../runtime/client/scripts/work-limits.ts) compiles each app
from the checkout, fills it with generated data at two sizes and restarts the
server. Two people then open the app, and the first of them performs each action
once. In Home, one person opens the app twice. The larger poll has 11 members,
of whom two open it. For each action the script counts:

- `rowsRead`, `rowsDecoded` and `steps` (SQLite virtual machine instructions in
  read statements), from the server's `CF_WORK_LOG`. Each is the sum over the
  connection that reads for pages and the connection that writes.
- `syncs`, from the same log. Only the connection that writes counts them.
- `messages` and `bytes`: the request, and every message that either open page
  receives because of it.

Bytes can exceed their limit by 2%. The other counts cannot exceed it at all.
The counts do not depend on the speed of the machine, so a debug build gives
the same result as a release build.

When a change needs more work, run `deno task work-limits --update`, commit the
new limits and state the increase in the pull request. When a change needs less
work, the check passes and lists the lower counts. Update the limits then too,
so that the gain is kept. `--app topics` measures one app.

The check does not see these changes:

- Work in the server's memory. The server loads most lists of these apps into
  memory when the first person opens the app, and later filters and sorts them
  there. After that, the database counts come mainly from search, writes and
  the server's own records. A slower filter in an app changes no count unless
  it also changes what is sent.
- The number of requests that the page makes. The check does not open a browser
  and sends one request for each action.
- Work that the server does outside a request, and signing in.
- Time.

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
hours and on manual dispatch. The two jobs keep their results for 90 days.

- The dashboard job runs `deno bench --json` over selected benchmarks in
  `base/collections`, `base/js-values` and `dashboard` on `ubuntu-32-core`. Its
  `bench-results` artifact contains JSON stdout and a copy of stderr.
  The key tile tracks cache hits and deep equality of dense object arrays.
  The job then times the Topics page in Chrome, on a generated board of 4,800
  topics at a 28 ms round trip and 15 Mbit/s, and
  `tasks/add-topics-benchmarks.ts` adds five of its timings to the same report.
  They are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=topics%20page`. These times are mostly
  simulated network wait, so read them without the machine calibration. Opening
  and reloading the board use the demo client, not the web shell.
- The compiled row job runs the [Topics workload](../../runtime/core/workloads/topics/README.md)
  in release mode on `ubuntu-24.04`. The `compiled-row-bench-results` artifact
  contains `topics-figures.jsonl`. Each run starts with metadata followed by
  the workload's measurements. The dashboard reads only `bench-results`.

## The nightly comparison of the Topics page

The Topics page timing workflow (`.github/workflows/topics-timing.yml`) times
`main` against a baseline commit every night, both on one machine, and writes a
table to the run's summary. `deno task bench-topics-guard` runs the same
comparison locally. It builds both versions, discards one run of each and times
each version twice. It compares each version's lowest time and lowest byte count.

`runtime/client/bench/topics-timing-baseline.json` names the baseline commit and
the limits: one for time, and a smaller one for the bytes an action moves over
the socket, which hardly vary between runs. The workflow only reports. Without
`--report-only`, the task fails when an action exceeds either limit.

After a gain lands on `main`, move the baseline to that commit, so that a later
slowdown is measured from the faster version. Move it too when the generated
board changes, because the task refuses to compare different boards.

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
