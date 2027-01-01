import { expect } from "@std/expect";

import { minOf } from "@commonfabric/collections/math";
import { describe, it } from "@commonfabric/test-support/test";

import { findCause } from "./bench-cause.ts";
import {
  checkEnvironment,
  commitsSince,
  compareRuns,
  confirmed,
  describeLimits,
  describeProcessors,
  finding,
  lastRelated,
  readOptions,
  type Run,
  runVersions,
  slownessOf,
  table,
  timeLimits,
} from "./bench-guard.ts";

describe("bench-guard", () => {
  const benchmark = {
    name: "Bakery",
    actions: { glaze: "Glaze a donut", fry: "Fry a donut" },
    measures: {
      ms: { name: "time", unit: "ms", limitPercent: 15 },
      bytes: { name: "socket bytes", unit: "B", limitPercent: 2 },
    },
    order: { baselineTurns: [true, false], combine: minOf },
  };
  const together = { ...benchmark, order: { rounds: 3 } };

  /** Frying may move 10% more bytes, and glazing 2%. */
  const lenient = {
    ...benchmark,
    measures: {
      ...benchmark.measures,
      bytes: { ...benchmark.measures.bytes, actionLimits: { fry: 10 } },
    },
  };

  /** A run in which glazing and frying take the given times. */
  function timed(glaze: number, fry = 100, bytes = 1000, data = "a"): Run {
    return {
      data,
      values: { glaze: { ms: glaze, bytes }, fry: { ms: fry, bytes } },
    };
  }

  const compare = (before: Run[], after: Run[]) =>
    compareRuns(benchmark, before, after);

  describe("checkEnvironment()", () => {
    it("throws for a variable that makes both versions share programs", () => {
      for (const name of ["CF_RELEASE_DIR", "CF_TEST_BIN_DIR"]) {
        expect(() => checkEnvironment(["HOME", name])).toThrow(name);
      }
    });

    it("accepts other variables", () => {
      expect(() => checkEnvironment(["HOME", "CARGO_TARGET_DIR"])).not
        .toThrow();
    });
  });

  describe("compareRuns()", () => {
    it("returns the change between the combined values of each version", () => {
      const [glaze] = compare(
        [timed(1000), timed(1100)],
        [timed(1900), timed(1100)],
      );
      expect(glaze.action).toBe("glaze");
      expect(glaze.measures.ms)
        .toMatchObject({ before: 1000, after: 1100, over: false });
      expect(glaze.measures.ms.percent).toBeCloseTo(10);
    });

    it("combines a version's values with the benchmark's function", () => {
      const [glaze] = compareRuns(
        {
          ...benchmark,
          order: { baselineTurns: [], combine: (values) => values[1] },
        },
        [timed(1), timed(2), timed(3)],
        [timed(4), timed(5), timed(6)],
      );
      expect(glaze.measures.ms).toMatchObject({ before: 2, after: 5 });
    });

    it("takes the middle ratio of versions that ran together", () => {
      const [glaze] = compareRuns(
        together,
        [timed(100), timed(200), timed(400)],
        [timed(120), timed(220), timed(1200)],
      );
      expect(glaze.measures.ms.before).toBe(200);
      expect(glaze.measures.ms.after).toBeCloseTo(240);
      expect(glaze.measures.ms.percent).toBeCloseTo(20);
    });

    it("throws when a run has none beside it", () => {
      expect(() => compareRuns(together, [timed(1), timed(1)], [timed(1)]))
        .toThrow("Missing runs");
    });

    it("marks only the actions that slowed by more than the limit", () => {
      const slower = (after: Run) =>
        compare([timed(1000)], [after])
          .filter(({ measures }) => measures.ms.over)
          .map(({ action }) => action);
      expect(slower(timed(1150))).toEqual([]);
      expect(slower(timed(1151))).toEqual(["glaze"]);
      expect(slower(timed(500, 116))).toEqual(["fry"]);
    });

    it("holds an action to its own limit when it has one", () => {
      const over = (bytes: number) =>
        compareRuns(lenient, [timed(1000)], [timed(1000, 100, bytes)])
          .map(({ measures }) => measures.bytes.over);
      expect(over(1100)).toEqual([true, false]);
      expect(over(1101)).toEqual([true, true]);
    });

    it("holds each measure to its own limit", () => {
      const over = (bytes: number) =>
        compare([timed(1000)], [timed(1000, 100, bytes)])
          .map(({ measures }) => [measures.ms.over, measures.bytes.over]);
      expect(over(1020)).toEqual(Array(2).fill([false, false]));
      expect(over(1021)).toEqual(Array(2).fill([false, true]));
    });

    it("throws when the versions generate different data", () => {
      expect(() => compare([timed(1)], [timed(1, 100, 1000, "b")]))
        .toThrow("Move the baseline");
    });

    it("throws when a version has no runs or lacks a value", () => {
      expect(() => compare([], [timed(1)])).toThrow("Missing runs");
      expect(() => compare([timed(1)], [{ data: "a", values: {} }]))
        .toThrow("Missing ms of glaze");
    });
  });

  describe("confirmed()", () => {
    /** The confirmed changes of a comparison and its repeat. */
    const both = (first: Run, repeat: Run) =>
      confirmed(
        compare([timed(1000)], [first]),
        compare([timed(1000)], [repeat]),
        compare([timed(1000)], [first, repeat]),
      );

    it("returns only the actions that fail in both comparisons", () => {
      expect(both(timed(1300, 130), timed(1300)).map((c) => c.action))
        .toEqual(["glaze"]);
      expect(both(timed(1300), timed(1000, 130))).toEqual([]);
    });

    it("requires the same measure to fail twice", () => {
      expect(both(timed(1300), timed(1000, 100, 1100))).toEqual([]);
    });

    it("takes the values from all runs", () => {
      const [glaze] = both(timed(1300), timed(1200));
      expect(glaze.measures.ms)
        .toMatchObject({ before: 1000, after: 1200, over: true });
    });
  });

  describe("slownessOf()", () => {
    it("places a version's combined time between the two versions", () => {
      const [glaze] = compare([timed(1000)], [timed(1400)]);
      const slowness = (...runs: Run[]) =>
        slownessOf(benchmark, glaze, runs, []);
      expect(slowness(timed(1300), timed(1100))).toEqual([0.25]);
      expect(slowness(timed(1300), timed(1400))).toEqual([0.75]);
    });

    it("judges only by the measures that are over their limit", () => {
      const bytes = (value: number) => timed(1000, 100, value);
      const [glaze] = compare([bytes(1000)], [bytes(1100)]);
      expect(slownessOf(benchmark, glaze, [timed(5000, 100, 1040)], []))
        .toEqual([0.4]);
    });

    it("judges a version by the slow version that ran beside it", () => {
      const [glaze] = compareRuns(together, [timed(1000)], [timed(1400)]);
      // The machine is twice as slow as when the two versions were compared.
      const [slowness] = slownessOf(
        together,
        glaze,
        [timed(2200)],
        [timed(2800)],
      );
      expect(slowness).toBeCloseTo(0.25);
    });
  });

  describe("runVersions()", () => {
    /** Two programs that record when they start and end. */
    function recorder() {
      const events: string[] = [];
      const program = (name: string) => async (root: string): Promise<Run> => {
        events.push(`start ${name} ${root}`);
        await Promise.resolve();
        events.push(`end ${name} ${root}`);
        return { values: { [name + " " + root]: { ms: events.length } } };
      };
      return { events, programs: [program("glaze"), program("fry")] };
    }

    it("runs one version at a time in the given turns", async () => {
      const { events, programs } = recorder();
      const { order } = benchmark;
      const { before, after } = await runVersions(
        { order, programs },
        "old",
        "new",
      );
      expect(events).toEqual([
        ...["start glaze old", "end glaze old", "start fry old", "end fry old"],
        ...["start glaze new", "end glaze new", "start fry new", "end fry new"],
      ]);
      expect(before.map(({ values }) => Object.keys(values)))
        .toEqual([["glaze old", "fry old"]]);
      expect(after.map(({ values }) => Object.keys(values)))
        .toEqual([["glaze new", "fry new"]]);
    });

    it("starts each program in both versions at the same moment", async () => {
      const { events, programs } = recorder();
      const { before, after } = await runVersions(
        { order: { rounds: 2 }, programs },
        "old",
        "new",
      );
      const round = (name: string) => [
        ...[`start ${name} old`, `start ${name} new`],
        ...[`end ${name} old`, `end ${name} new`],
      ];
      expect(events).toEqual(
        ["glaze", "glaze", "fry", "fry"].flatMap(round),
      );
      expect(before.map(({ values }) => Object.keys(values)))
        .toEqual(Array(2).fill(["glaze old", "fry old"]));
      expect(after.map(({ values }) => Object.keys(values)))
        .toEqual(Array(2).fill(["glaze new", "fry new"]));
    });

    it("waits for both versions before it throws the error of one", async () => {
      const finish = Promise.withResolvers<Run>();
      const program = (root: string) =>
        root === "old" ? Promise.reject(new Error("Burnt")) : finish.promise;
      let error: Error | undefined;
      const running = runVersions(
        { order: { rounds: 1 }, programs: [program] },
        "old",
        "new",
      ).catch((reason) => {
        error = reason;
      });
      // A timer runs after every settled promise has been handled.
      await new Promise((resolve) => setTimeout(resolve));
      expect(error).toBeUndefined();
      finish.resolve({ values: {} });
      await running;
      expect(error?.message).toBe("Burnt");
    });
  });

  describe("describeLimits()", () => {
    it("names each measure's limit", () => {
      expect(describeLimits(benchmark))
        .toEqual(["15% for time", "2% for socket bytes"]);
    });

    it("adds the actions with a limit of their own", () => {
      expect(describeLimits(lenient)[1])
        .toBe('2% for socket bytes (10% for "Fry a donut")');
    });
  });

  describe("describeProcessors()", () => {
    it("names a model once, with the number of processors", () => {
      expect(describeProcessors([{ model: "Oven 9 " }, { model: "Oven 9 " }]))
        .toBe("Oven 9, logical processors: 2");
    });

    it("names each model of a machine that has several", () => {
      expect(describeProcessors([{ model: "Oven 9" }, { model: "Grill 2" }]))
        .toBe("Oven 9 and Grill 2, logical processors: 2");
    });

    it("says when the model is unknown", () => {
      expect(describeProcessors([{ model: "" }]))
        .toBe("unknown processor, logical processors: 1");
    });
  });

  describe("finding()", () => {
    const versions = { accepted: "a", tested: "c", run: "url" };
    const commit = { sha: "c", author: "Ada", title: "Change the glaze" };
    const slow = compare([timed(1000)], [timed(1400)]).slice(0, 1);

    it("gives an action's measures, and the commits that can be the cause", () => {
      const causes = new Map([["glaze", { after: "a", commits: ["c"] }]]);
      expect(finding(benchmark, versions, slow, [commit], causes)).toEqual({
        benchmark: "Bakery",
        ...versions,
        slowdowns: [{
          action: "Glaze a donut",
          measures: [
            {
              name: "time",
              unit: "ms",
              before: 1000,
              after: 1400,
              limitPercent: 15,
            },
            {
              name: "socket bytes",
              unit: "B",
              before: 1000,
              after: 1000,
              limitPercent: 2,
            },
          ],
          cause: { after: "a", commits: [commit] },
        }],
      });
    });

    it("gives the limit that the action was held to", () => {
      const both = compareRuns(lenient, [timed(1000)], [timed(1400, 200)]);
      const { slowdowns } = finding(lenient, versions, both, [], new Map());
      expect(slowdowns.map(({ measures }) => measures[1])).toEqual(
        [2, 10].map((limitPercent) => ({
          name: "socket bytes",
          unit: "B",
          limitPercent,
          before: 1000,
          after: 1000,
        })),
      );
    });

    it("leaves out a cause that was not searched for", () => {
      const [slowdown] =
        finding(benchmark, versions, slow, [], new Map()).slowdowns;
      expect("cause" in slowdown).toBe(false);
    });
  });

  describe("commitsSince() and lastRelated()", () => {
    it("skip commits that change none of the paths", async () => {
      const root = await Deno.makeTempDir();
      try {
        const git = async (...args: string[]) => {
          const { success, stdout } = await new Deno.Command("git", {
            args: [
              ...["-c", "user.name=Ada", "-c", "user.email=ada@example.org"],
              ...["-c", "commit.gpgsign=false", ...args],
            ],
            cwd: root,
          }).output();
          if (!success) throw new Error("git " + args[0] + " failed");
          return new TextDecoder().decode(stdout).trim();
        };
        const commit = async (path: string, title: string) => {
          await Deno.mkdir(root + "/docs", { recursive: true });
          await Deno.writeTextFile(root + "/" + path, title);
          await git("add", ".");
          await git("commit", "-q", "-m", title);
          return git("rev-parse", "HEAD");
        };
        await git("init", "-q");
        const accepted = await commit("page.ts", "Accepted");
        const first = await commit("page.ts", "Slower");
        const docs = await commit("docs/page.md", "Describe it");
        const last = await commit("server.rs", "Faster");
        await commit("README.md", "Mention it");
        const paths = [".", ":!docs", ":!*.md"];
        expect(await commitsSince(root, accepted, paths)).toEqual([
          { sha: first, author: "Ada", title: "Slower" },
          { sha: last, author: "Ada", title: "Faster" },
        ]);
        expect(await lastRelated(root, docs, paths)).toBe(first);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("readOptions()", () => {
    const accepted = "a".repeat(40);

    it("returns the accepted version and a search limit by default", () => {
      expect(readOptions({ "report-only": false }, accepted)).toEqual({
        baseline: accepted,
        searchMinutes: 190,
        reportOnly: false,
      });
    });

    it("leaves out an empty passed version", () => {
      const options = readOptions(
        { passed: "", "report-only": true },
        accepted,
      );
      expect(options?.passed).toBeUndefined();
    });

    it("returns `undefined` for an invalid option", () => {
      const invalid = [
        { baseline: "main" },
        { output: "" },
        { finding: "" },
        { passed: "main" },
        { "search-minutes": "soon" },
        { "search-minutes": "Infinity" },
      ];
      for (const flags of invalid) {
        expect(readOptions({ "report-only": false, ...flags }, accepted))
          .toBeUndefined();
      }
    });
  });

  describe("table()", () => {
    it("returns a row for each measure and names those over the limit", () => {
      const text = table(
        benchmark,
        compare([timed(1000)], [timed(1200, 0.0512345)]),
      );
      expect(text).toContain(
        "| Glaze a donut | 1000 ms | 1200 ms | +20.0% (over the limit) |",
      );
      expect(text).toContain("| Fry a donut | 100 ms | 0.05123 ms | -99.9% |");
      expect(text).toContain(
        "| Fry a donut, socket bytes | 1000 B | 1000 B | +0.0% |",
      );
      expect(text.split("\n")).toHaveLength(6);
    });
  });

  describe("timeLimits()", () => {
    /** Searches `count` commits when each version takes `minutes` to time. */
    async function search(count: number, minutes: number) {
      const versionMinutes = 25;
      const limits = timeLimits({ versionMinutes }, 190);
      const commits = Array.from({ length: count }, (_, i) => "c" + i);
      let elapsed = 0;
      const timer = (limit: number) => ({
        slowness: (commit: string) => {
          elapsed += minutes;
          return Promise.resolve([commits.indexOf(commit) >= 40 ? 1 : 0]);
        },
        hasTime: () => elapsed + versionMinutes <= limit,
      });
      const cause = await findCause(
        { accepted: "a", commits, passed: "c0" },
        timer(limits.search),
        timer(limits.check),
      );
      return { cause, elapsed };
    }

    it("leaves time to confirm a commit that took seven timings to find", async () => {
      const { cause, elapsed } = await search(64, 19);
      expect(cause).toEqual({ after: "c39", commits: ["c40"] });
      expect(elapsed).toBe(9 * 19);
    });

    it("leaves time to confirm when the search used all of its own", async () => {
      expect(timeLimits({ versionMinutes: 25 }, 190))
        .toEqual({ search: 190, check: 240 });
      const { cause, elapsed } = await search(64, 190 / 7);
      expect(cause.commits).toEqual(["c40"]);
      expect(elapsed).toBeGreaterThan(190);
    });
  });
});
