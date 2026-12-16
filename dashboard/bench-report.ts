/**
 * Reads a `deno bench --json` report, and says what a report lacks for the
 * benchmark tiles to use it.
 *
 * Both halves belong together because both turn on one thing: the key a
 * measurement is filed under, which is its file, its group, and its name. That
 * key is the identity of a chart series across runs and across months, so the
 * text of a benchmark's group is part of the dashboard's contract with the
 * benchmark, not a label the benchmark owns. Renaming a group starts a new
 * series and abandons the old one; the key tile trends a handful of keys and
 * nothing else, so renaming one costs it a share of what it reads.
 *
 * Nothing here reads the environment or the network, so the Benchmarks
 * workflow can run the check over the report it is about to upload with no
 * grant beyond reading the file. `tasks/check-bench-report.ts` is the
 * command that does.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { BenchmarkStats } from "./benchmark-history-cache.ts";

/** One benchmark in a `deno bench --json` report. */
export interface Bench {
  origin: string;
  group: string | null;
  name: string;
  results: { ok?: Partial<BenchmarkStats> }[];
}

// A report names each benchmark file by its absolute path. The part of that
// path that belongs to the checkout ends where the first directory holding
// packages begins, or, for a checkout whose packages lived under `packages/`,
// where that directory begins. The first such directory is used rather than
// the last, because a package can contain a directory with one of these names.
// This assumes that no directory above the checkout has one of these names.
const CHECKOUT_PREFIX =
  /^file:\/\/.*?\/(?=(?:base|connectors|dashboard|packages|patterns|runtime)\/)/;

// The current directory of each package that had benchmarks when the packages
// lived under `packages/`. Keys from older reports are mapped through this
// table, so each benchmark keeps one series of results.
export const MOVED_PACKAGES: Readonly<Record<string, string>> = {
  "content-hash": "base/content-hash",
  dashboard: "dashboard",
  "data-model": "base/data-model",
  fuse: "runtime/fuse",
  html: "runtime/html",
  memory: "runtime/memory",
  patterns: "patterns",
  piece: "runtime/piece",
  runner: "runtime/runner",
  "runtime-client": "runtime/runtime-client",
  "state-inspector": "runtime/state-inspector",
  utils: "base/utils",
};

// The current path of each benchmark file that moved out of the package it
// was in. Keys are mapped through this table after `MOVED_PACKAGES`.
export const MOVED_BENCH_FILES: Readonly<Record<string, string>> = {
  "base/utils/bench/bigint.bench.ts": "base/bytes/bench/bigint.bench.ts",
  "base/utils/bench/index-tracking-stack.bench.ts":
    "base/collections/bench/index-tracking-stack.bench.ts",
  "base/utils/src/arrays.bench.ts": "base/js-values/src/arrays.bench.ts",
  "base/utils/src/buffers.bench.ts": "base/bytes/src/buffers.bench.ts",
  "base/utils/src/cache.bench.ts": "base/collections/src/cache.bench.ts",
  "base/utils/test/deep-equal.bench.ts":
    "base/js-values/test/deep-equal.bench.ts",
  "base/utils/test/path-key-map.bench.ts":
    "base/collections/test/path-key-map.bench.ts",
  "base/utils/test/string-tuple-key.bench.ts":
    "base/collections/test/string-tuple-key.bench.ts",
};

/**
 * A series key as the current layout spells it. A key from a report or cache
 * written while the packages lived under `packages/` names its file there, and
 * one written before its file moved to another package names the old file.
 */
export const currentBenchKey = (key: string): string => {
  const inPackage = key.replace(
    /^packages\/([^/]+)\//,
    (whole, name: string) =>
      MOVED_PACKAGES[name] === undefined ? whole : `${MOVED_PACKAGES[name]}/`,
  );
  const file = inPackage.split(" > ", 1)[0]!;
  const current = MOVED_BENCH_FILES[file];
  return current === undefined
    ? inPackage
    : `${current}${inPackage.slice(file.length)}`;
};

/** The identity of a chart series: file, group, and benchmark name. */
export const benchKey = (b: Bench): string =>
  currentBenchKey(
    `${b.origin.replace(CHECKOUT_PREFIX, "")} > ${
      b.group ? b.group + "/" : ""
    }${b.name}`,
  );

// The benchmarks that measure the machine rather than the repository. The
// Benchmarks workflow runs this file alongside the product benchmarks and its
// bodies call no repository code, so what moves them between two runs on one
// processor is the host. They are the tile's ruler, not one of the things it
// measures: they set each run's machine factor and take no other part, so they
// are absent from the index, from the benchmark count, and from the
// drill-down. Runs from before the calibration landed carry none, and read
// uncorrected.
export const CALIBRATION_FILE =
  "dashboard/machine-calibration.bench.ts";

export const isCalibrationKey = (key: string): boolean =>
  key.startsWith(`${CALIBRATION_FILE} > `);

/**
 * The measurements the key tile and its drill-down trend. Written as whole
 * keys rather than as the names alone, so that moving one of these benchmarks
 * to another file is caught here as well: the file is a third of what makes a
 * chart series, and moving it abandons that series the same way a rename does.
 */
export const KEY_BENCHMARKS: readonly string[] = [
  "base/collections/src/cache.bench.ts > LRUCache (linked list) - sequential get (hit)",
  "base/js-values/test/deep-equal.bench.ts > dense-arrays/deepEqual - 1000-element dense object arrays (equal)",
];

// Keep archived measurements visible under their original series keys.
// Only the live benchmarks above have to appear in a new report.
const ARCHIVED_KEYS = [
  "runtime/memory/test/v2-engine-read.bench.ts > engine read/256 docs at head",
  "runtime/memory/test/v2-engine-read.bench.ts > engine read/256 docs on a fork",
  "runtime/piece/test/piece-cold-runtime.bench.ts > PiecesController.getDefaultPattern(runIt=true, fresh runtime)",
  "runtime/piece/test/piece-cold-runtime.bench.ts > PiecesController.add(single persisted piece, fresh runtime)",
  "patterns/integration/topic-board-navigation.bench.ts > " +
  "topic board/journey",
  "patterns/integration/topic-board-scale.bench.ts > " +
  "topic board scale/100",
  "patterns/integration/fabrichat-setup.bench.ts > " +
  "fabrichat setup/home cold",
  "patterns/integration/fabrichat-setup.bench.ts > " +
  "fabrichat setup/home warm",
  "patterns/integration/fabrichat-setup.bench.ts > " +
  "fabrichat setup/room",
];

/**
 * Selects the product measurements shared by the key tile and its drilldown.
 */
export const isKeyBenchmark = (key: string): boolean =>
  KEY_BENCHMARKS.includes(key) || ARCHIVED_KEYS.includes(key);

/** Where the report begins, wherever stdout put it. */
const REPORT_START = /\{\s*"version"\s*:/;

// deno bench --json -> processor identity plus benchmark timings. A benchmark's
// own console output can precede the JSON report on stdout, so parse from the
// report object.
export function parseBenchmarkReport(
  json: string,
): { cpu?: string; metrics: Map<string, BenchmarkStats> } {
  const at = json.match(REPORT_START);
  const data = JSON.parse(at ? json.slice(at.index) : json) as {
    cpu?: unknown;
    benches?: Bench[];
  };
  const cpu = typeof data.cpu === "string" && data.cpu.trim().length > 0
    ? data.cpu.trim()
    : undefined;
  const m = new Map<string, BenchmarkStats>();
  for (const b of data.benches ?? []) {
    const ok = b.results?.[0]?.ok;
    if (!ok || typeof ok.avg !== "number") continue;
    const n = (v: number | undefined, d: number) =>
      typeof v === "number" ? v : d;
    m.set(benchKey(b), {
      min: n(ok.min, ok.avg),
      avg: ok.avg,
      max: n(ok.max, ok.avg),
      p75: n(ok.p75, ok.avg),
      p99: n(ok.p99, ok.avg),
      p995: n(ok.p995, ok.avg),
      p999: n(ok.p999, ok.avg),
    });
  }
  return { cpu, metrics: m };
}

/**
 * What a report lacks for the tiles to read it, or undefined when it lacks
 * nothing. Each of these is something the collection passes over in silence: a
 * report that will not parse or names no processor is dropped whole, and
 * measurements a selection does not match leave that tile's series empty. A
 * chart that quietly thins says nothing about when it started, so the run that
 * produced such a report fails instead, and names what went missing.
 */
export function benchmarkReportProblem(json: string): string | undefined {
  const at = json.match(REPORT_START);
  if (at === null) return "stdout carries no deno bench --json report";
  const stray = json.slice(0, at.index).trim();
  if (stray.length) {
    const quoted = JSON.stringify(
      stray.length > 60 ? `${stray.slice(0, 60)}\u2026` : stray,
    );
    return `stdout carried ${quoted} ahead of the report; the workflow sends ` +
      "the whole of stdout to the artifact, so a line printed a moment later " +
      "lands inside the report and takes every benchmark in the run with it";
  }
  let report: { cpu?: string; metrics: Map<string, BenchmarkStats> };
  try {
    report = parseBenchmarkReport(json);
  } catch (error) {
    const reason = describeFailure(error);
    return `the report does not parse: ${reason}`;
  }
  if (report.cpu === undefined) {
    return "the report names no processor, so every chart drops the run";
  }
  const keys = [...report.metrics.keys()];
  if (!keys.some((key) => !isCalibrationKey(key))) {
    return "the report carries no product benchmark measurements";
  }
  if (!keys.some(isCalibrationKey)) {
    return `the report carries no ${CALIBRATION_FILE} measurements, so a ` +
      "busy host cannot be told from a code change";
  }
  const missing = KEY_BENCHMARKS.filter((key) => !report.metrics.has(key));
  if (missing.length) {
    return `the report carries no ${
      missing.map((key) => JSON.stringify(key)).join(" or ")
    }, which the key benchmarks tile trends; a ` +
      "benchmark that moved takes its dashboard history with it";
  }
  return undefined;
}
