# Benchmarks

How the repository's `deno bench` files run in CI, where their results are
charted, and the constraints a bench file must satisfy for that tracking to
work.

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
- The compiled row job runs the [Topics workload](../../runtime/core/workloads/topics/README.md)
  in release mode on `ubuntu-24.04`. The `compiled-row-bench-results` artifact
  contains `topics-figures.jsonl`. Each run starts with metadata followed by
  the workload's measurements. The dashboard reads only `bench-results`.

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
For end-to-end browser measurements use `deno task bench-row-demos`.
See [the reference machine](compiled-row-reference-machine.md) and
[measurement targets](../specs/compiled-row-runtime/01-targets-and-measurement.md)
before comparing runs.
