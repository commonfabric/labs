/**
 * Every fixture here is a `deno bench --json` report built by hand, so the
 * shape under test is the one the artifact carries.
 */

import { expect } from "@std/expect";

import {
  type Bench,
  benchKey,
  benchmarkReportProblem,
  CALIBRATION_FILE,
  currentBenchKey,
  isCalibrationKey,
  isKeyBenchmark,
  KEY_BENCHMARKS,
  MOVED_BENCH_FILES,
  MOVED_PACKAGES,
  parseBenchmarkReport,
} from "./bench-report.ts";
import { describe, it } from "@commonfabric/test-support/test";

const NAVIGATION =
  "patterns/integration/topic-board-navigation.bench.ts";
const SCALE = "patterns/integration/topic-board-scale.bench.ts";
const SETUP = "patterns/integration/fabrichat-setup.bench.ts";

const CACHE = "base/collections/src/cache.bench.ts";
const DEEP_EQUAL = "base/js-values/test/deep-equal.bench.ts";
const HIT = "LRUCache (linked list) - sequential get (hit)";
const EQUAL = "deepEqual - 1000-element dense object arrays (equal)";
const ENGINE = "runtime/memory/test/v2-engine-read.bench.ts";
const PIECE = "runtime/piece/test/piece-cold-runtime.bench.ts";
const GET_DEFAULT = "PiecesController.getDefaultPattern(runIt=true, fresh runtime)";
const ADD = "PiecesController.add(single persisted piece, fresh runtime)";

const STATS = {
  min: 1,
  avg: 2,
  max: 3,
  p75: 2,
  p99: 3,
  p995: 3,
  p999: 3,
};

const bench = (
  origin: string,
  group: string | null,
  name: string,
  ok: Partial<typeof STATS> = STATS,
): Bench => ({
  origin: `file:///home/runner/work/labs/labs/${origin}`,
  group,
  name,
  results: [{ ok }],
});

/** The entry `deno bench` writes for a benchmark whose body threw. */
const threw = (b: Bench): Bench => ({ ...b, results: [{}] });

const report = (benches: Bench[]): string =>
  JSON.stringify({ version: 1, cpu: "AMD EPYC 9V74", benches });

/** A report carrying everything the tiles read. */
const completeBenches = (): Bench[] => [
  bench(CALIBRATION_FILE, null, "integer arithmetic"),
  bench(CACHE, null, HIT),
  bench(DEEP_EQUAL, "dense-arrays", EQUAL),
  bench(ENGINE, "engine read", "256 docs at head"),
  bench(ENGINE, "engine read", "256 docs on a fork"),
  bench(PIECE, null, GET_DEFAULT),
  bench(PIECE, null, ADD),
  bench(NAVIGATION, "topic board", "journey"),
  bench(SCALE, "topic board scale", "100"),
  bench(SETUP, "fabrichat setup", "home cold"),
  bench(SETUP, "fabrichat setup", "home warm"),
  bench(SETUP, "fabrichat setup", "room"),
];

describe("bench-report", () => {
  describe("benchKey()", () => {
    it("returns the file relative to the checkout, then the group and the benchmark", () => {
      expect(benchKey(bench(NAVIGATION, "topic board", "journey")))
        .toBe(`${NAVIGATION} > topic board/journey`);
    });

    it("returns the current path of a file a report names under `packages/`", () => {
      expect(benchKey({
        ...bench(CALIBRATION_FILE, null, "integer arithmetic"),
        origin:
          "file:///home/runner/work/labs/labs/packages/dashboard/machine-calibration.bench.ts",
      })).toBe(`${CALIBRATION_FILE} > integer arithmetic`);
      expect(benchKey({
        ...bench(NAVIGATION, "topic board", "journey"),
        origin:
          "file:///home/runner/work/labs/labs/packages/patterns/integration/topic-board-navigation.bench.ts",
      })).toBe(`${NAVIGATION} > topic board/journey`);
    });

    it("returns the path from the first directory holding packages", () => {
      expect(benchKey({
        ...bench(CALIBRATION_FILE, null, "x"),
        origin: "file:///w/labs/runtime/runner/src/utils/oven.bench.ts",
      })).toBe("runtime/runner/src/utils/oven.bench.ts > x");
    });

    it("leaves a file under `packages/` alone where no package moved from there", () => {
      expect(benchKey({
        ...bench(CALIBRATION_FILE, null, "x"),
        origin: "file:///w/packages/bakery/oven.bench.ts",
      })).toBe("packages/bakery/oven.bench.ts > x");
    });

    it("maps each package the way the test-identity aliases record its move", async () => {
      const aliases = new Map(
        (await Deno.readTextFile(
          new URL(
            "../tasks/test-identity-aliases/moved-paths.jsonl",
            import.meta.url,
          ),
        )).split("\n").filter((line) => line.length > 0).map((line) => {
          const { from, to } = JSON.parse(line);
          return [from.p, to.p];
        }),
      );
      for (const [name, dir] of Object.entries(MOVED_PACKAGES)) {
        expect({ name, dir: aliases.get(`packages/${name}`) })
          .toEqual({ name, dir });
      }
    });

    it("maps each moved benchmark file the way the test-identity aliases record its move", async () => {
      const aliases = new Map(
        (await Deno.readTextFile(
          new URL(
            "../tasks/test-identity-aliases/moved-paths.jsonl",
            import.meta.url,
          ),
        )).split("\n").filter((line) => line.length > 0).map((line) => {
          const { from, to } = JSON.parse(line);
          return [from.p, to.p];
        }),
      );
      for (const [from, to] of Object.entries(MOVED_BENCH_FILES)) {
        expect({ from, to: aliases.get(from) }).toEqual({ from, to });
      }
    });

    it("maps a key naming a moved benchmark file, from either earlier layout", () => {
      const now = "base/collections/src/cache.bench.ts > LRUCache > get";
      expect(currentBenchKey("base/utils/src/cache.bench.ts > LRUCache > get"))
        .toBe(now);
      expect(
        currentBenchKey("packages/utils/src/cache.bench.ts > LRUCache > get"),
      ).toBe(now);
      expect(currentBenchKey(now)).toBe(now);
      expect(currentBenchKey("base/utils/src/other.bench.ts > x"))
        .toBe("base/utils/src/other.bench.ts > x");
    });

    it("returns a key without a group for a benchmark that has none", () => {
      expect(benchKey(bench(CALIBRATION_FILE, null, "integer arithmetic")))
        .toBe(`${CALIBRATION_FILE} > integer arithmetic`);
    });
  });

  describe("isCalibrationKey()", () => {
    it("returns `true` for a measurement from the calibration file", () => {
      expect(isCalibrationKey(`${CALIBRATION_FILE} > integer arithmetic`))
        .toBe(true);
    });

    it("returns `false` for a product measurement", () => {
      expect(isCalibrationKey(`${NAVIGATION} > topic board/journey`))
        .toBe(false);
    });
  });

  describe("KEY_BENCHMARKS", () => {
    it("requires the cache and equality series in live reports", () => {
      expect([...KEY_BENCHMARKS]).toEqual([
        `${CACHE} > ${HIT}`,
        `${DEEP_EQUAL} > dense-arrays/${EQUAL}`,
      ]);
      const live = completeBenches().filter((b) =>
        [CACHE, DEEP_EQUAL, CALIBRATION_FILE].some((file) => b.origin.endsWith(file))
      );
      expect(benchmarkReportProblem(report(live))).toBeUndefined();
    });
  });

  describe("isKeyBenchmark()", () => {
    it("returns `true` for each key benchmark", () => {
      for (const key of KEY_BENCHMARKS) expect(isKeyBenchmark(key)).toBe(true);
      expect(isKeyBenchmark(`${ENGINE} > engine read/256 docs at head`)).toBe(true);
      expect(isKeyBenchmark(`${PIECE} > ${ADD}`)).toBe(true);
      expect(isKeyBenchmark(`${NAVIGATION} > topic board/journey`)).toBe(true);
      expect(isKeyBenchmark(`${SCALE} > topic board scale/100`)).toBe(true);
      expect(isKeyBenchmark(`${SETUP} > fabrichat setup/home cold`))
        .toBe(true);
      expect(isKeyBenchmark(`${SETUP} > fabrichat setup/home warm`))
        .toBe(true);
      expect(isKeyBenchmark(`${SETUP} > fabrichat setup/room`)).toBe(true);
    });

    it("returns `false` for a group that carries more than its stable name", () => {
      expect(
        isKeyBenchmark(`${NAVIGATION} > topic board (index demand)/journey`),
      ).toBe(false);
    });

    it("returns `false` for the same group and name in another file", () => {
      expect(isKeyBenchmark(`${SCALE} > topic board/journey`)).toBe(false);
    });

    it("returns `false` for another benchmark in the same file", () => {
      expect(isKeyBenchmark(`${NAVIGATION} > topic board/crossref`))
        .toBe(false);
      expect(isKeyBenchmark(`${SETUP} > fabrichat setup/profile`)).toBe(false);
      expect(isKeyBenchmark(`${SETUP} > fabrichat setup/reopen`)).toBe(false);
    });
  });

  describe("parseBenchmarkReport()", () => {
    it("returns the processor the report names", () => {
      expect(parseBenchmarkReport(report(completeBenches())).cpu)
        .toBe("AMD EPYC 9V74");
    });

    it("returns each measurement under its key", () => {
      const { metrics } = parseBenchmarkReport(report(completeBenches()));
      expect([...metrics.keys()]).toEqual([
        `${CALIBRATION_FILE} > integer arithmetic`,
        `${CACHE} > ${HIT}`,
        `${DEEP_EQUAL} > dense-arrays/${EQUAL}`,
        `${ENGINE} > engine read/256 docs at head`,
        `${ENGINE} > engine read/256 docs on a fork`,
        `${PIECE} > ${GET_DEFAULT}`,
        `${PIECE} > ${ADD}`,
        `${NAVIGATION} > topic board/journey`,
        `${SCALE} > topic board scale/100`,
        `${SETUP} > fabrichat setup/home cold`,
        `${SETUP} > fabrichat setup/home warm`,
        `${SETUP} > fabrichat setup/room`,
      ]);
    });

    it("returns the mean in place of a timing the report leaves out", () => {
      const benches = [bench(NAVIGATION, "topic board", "journey", { avg: 7 })];
      const { metrics } = parseBenchmarkReport(report(benches));
      expect(metrics.get(`${NAVIGATION} > topic board/journey`))
        .toEqual({ min: 7, avg: 7, max: 7, p75: 7, p99: 7, p995: 7, p999: 7 });
    });

    it("returns no measurement for a benchmark that threw", () => {
      const benches = [threw(bench(NAVIGATION, "topic board", "journey"))];
      expect(parseBenchmarkReport(report(benches)).metrics.size).toBe(0);
    });
  });

  describe("benchmarkReportProblem()", () => {
    it("returns `undefined` for a report carrying everything the tiles read", () => {
      expect(benchmarkReportProblem(report(completeBenches())))
        .toBe(undefined);
    });

    it("returns `undefined` for a report stdout carries nothing else beside", () => {
      expect(benchmarkReportProblem(`\n${report(completeBenches())}\n`))
        .toBe(undefined);
    });

    it("returns the absence for output carrying no report at all", () => {
      expect(benchmarkReportProblem("Task bench deno bench --json\n"))
        .toBe("stdout carries no deno bench --json report");
    });

    it("returns the parse failure for a report that was cut short", () => {
      const json = report(completeBenches());
      expect(benchmarkReportProblem(json.slice(0, json.length - 20)))
        .toMatch(/^the report does not parse: /);
    });

    it("returns the stray output a benchmark printed ahead of the report", () => {
      // The tiles read past a prefix, so this one report charts. The next line
      // that module prints lands inside the report instead, which is why the
      // run that printed it fails here rather than the run that follows.

      expect(benchmarkReportProblem(`seeding\n${report(completeBenches())}`))
        .toMatch(/stdout carried "seeding" ahead of the report/);
    });

    it("returns long stray output cut down", () => {
      const stray = "x".repeat(200);
      const problem = benchmarkReportProblem(
        `${stray}\n${report(completeBenches())}`,
      );
      expect(problem).toContain(`${"x".repeat(60)}…`);
      expect(problem).not.toContain("x".repeat(61));
    });

    it("returns the missing processor for a report that names none", () => {
      const json = JSON.stringify({ version: 1, benches: completeBenches() });
      expect(benchmarkReportProblem(json)).toMatch(/names no processor/);
    });

    it("returns the missing measurements for a report of calibration alone", () => {
      const benches = [bench(CALIBRATION_FILE, null, "integer arithmetic")];
      expect(benchmarkReportProblem(report(benches)))
        .toMatch(/no product benchmark measurements/);
    });

    it("returns the missing calibration for a report of product benchmarks alone", () => {
      const benches = completeBenches().filter((b) =>
        !b.origin.endsWith(CALIBRATION_FILE)
      );
      expect(benchmarkReportProblem(report(benches)))
        .toContain(`no ${CALIBRATION_FILE} measurements`);
    });

    it("returns the key benchmark a renamed group took out of the report", () => {
      const benches = completeBenches().map((b) =>
        b.name === EQUAL ? { ...b, group: "read" } : b
      );
      expect(benchmarkReportProblem(report(benches)))
        .toContain(`no "${DEEP_EQUAL} > dense-arrays/${EQUAL}"`);
    });

    it("returns the key benchmark a moved file took out of the report", () => {
      const benches = completeBenches().map((b) =>
        b.name === HIT
          ? {
            ...b,
            origin: b.origin.replace(CACHE, "runtime/x/scale.bench.ts"),
          }
          : b
      );
      expect(benchmarkReportProblem(report(benches)))
        .toContain(`no "${CACHE} > ${HIT}"`);
    });

    it("returns every key benchmark when none is in the report", () => {
      const benches = [
        bench(CALIBRATION_FILE, null, "integer arithmetic"),
        bench(NAVIGATION, "topic board", "crossref"),
      ];
      const problem = benchmarkReportProblem(report(benches));
      for (const key of KEY_BENCHMARKS) expect(problem).toContain(key);
    });

    it("returns the key benchmark that threw rather than measured", () => {
      // `deno bench` writes a complete report when one benchmark throws, and
      // the entry it writes carries no `ok`. The tiles skip it, so a key
      // benchmark that threw is a key benchmark that is not there.

      const benches = completeBenches().map((b) =>
        b.name === HIT ? threw(b) : b
      );
      expect(benchmarkReportProblem(report(benches)))
        .toContain(`no "${CACHE} > ${HIT}"`);
    });
  });
});
