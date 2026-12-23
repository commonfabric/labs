import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkEnvironment,
  commitsSince,
  compareRuns,
  confirmed,
  finding,
  hasSlowdown,
  lastRelated,
  type Run,
  table,
} from "./bench-topics-guard.ts";

describe("bench-topics-guard", () => {
  /** A run in which each action takes the given time. */
  function timed(
    cold: number,
    search = 100,
    generated = "a",
    payloadBytes = 1000,
  ): Run {
    const key = "28ms-15mbps.topics.scale.4800.";
    return {
      gitSha: "0".repeat(40),
      snapshot: { generated },
      browser: {
        [key + "cold"]: { medianMs: cold, payloadBytes },
        [key + "reload"]: { medianMs: 300, payloadBytes },
        [key + "switchCold"]: { medianMs: 200, payloadBytes },
        [key + "switchNext"]: { medianMs: 100, payloadBytes },
        [key + "search"]: { medianMs: search, payloadBytes },
      },
    };
  }

  const limits = { ms: 15, bytes: 2 };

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
    it("returns the change between the fastest runs of each version", () => {
      const [cold] = compareRuns(
        [timed(1000), timed(1100)],
        [timed(1900), timed(1100)],
        limits,
      );
      expect(cold.action).toBe("cold");
      expect(cold.ms).toMatchObject({ before: 1000, after: 1100, over: false });
      expect(cold.ms.percent).toBeCloseTo(10);
    });

    it("takes the lowest bytes from any run of a version", () => {
      const [cold] = compareRuns(
        [timed(1000, 100, "a", 1010), timed(1100, 100, "a", 1000)],
        [timed(1000, 100, "a", 1015)],
        limits,
      );
      expect(cold.bytes).toMatchObject({ before: 1000, after: 1015 });
    });

    it("marks only the actions that slowed by more than the limit", () => {
      const slower = (after: Run) =>
        compareRuns([timed(1000)], [after], { ms: 25, bytes: 2 })
          .filter((c) => c.ms.over)
          .map((c) => c.action);
      expect(slower(timed(1250))).toEqual([]);
      expect(slower(timed(1251))).toEqual(["cold"]);
      expect(slower(timed(500, 126))).toEqual(["search"]);
    });

    it("holds socket bytes to their own limit", () => {
      const over = (bytes: number) =>
        compareRuns([timed(1000)], [timed(1000, 100, "a", bytes)], limits)
          .map((c) => [c.ms.over, c.bytes.over]);
      expect(over(1020)).toEqual(Array(5).fill([false, false]));
      expect(over(1021)).toEqual(Array(5).fill([false, true]));
    });

    it("throws when the versions generate different boards", () => {
      expect(() => compareRuns([timed(1)], [timed(1, 100, "b")], limits))
        .toThrow("Move the baseline");
    });

    it("throws when a version has no runs or lacks a timing", () => {
      expect(() => compareRuns([], [timed(1)], limits)).toThrow("Missing runs");
      expect(() =>
        compareRuns([timed(1)], [{ ...timed(1), browser: {} }], limits)
      )
        .toThrow("Missing timing 28ms-15mbps.topics.scale.4800.cold");
    });
  });

  describe("confirmed()", () => {
    const compare = (...after: Run[]) =>
      compareRuns([timed(1000)], after, limits);

    /** The confirmed changes of a comparison and its repeat. */
    const both = (first: Run, repeat: Run) =>
      confirmed(compare(first), compare(repeat), compare(first, repeat));

    it("returns only the actions that fail in both comparisons", () => {
      expect(both(timed(1300, 130), timed(1300)).map((c) => c.action))
        .toEqual(["cold"]);
      expect(both(timed(1300), timed(1000, 130))).toEqual([]);
    });

    it("requires the same measure to fail twice", () => {
      expect(both(timed(1300), timed(1000, 100, "a", 1100))).toEqual([]);
    });

    it("takes the values from all runs", () => {
      const [cold] = both(timed(1300), timed(1200));
      expect(cold.ms).toMatchObject({ before: 1000, after: 1200, over: true });
    });
  });

  describe("hasSlowdown()", () => {
    it("tells which version the lowest time is nearer to", () => {
      const [cold] = compareRuns([timed(1000)], [timed(1400)], limits);
      expect(hasSlowdown(cold, [timed(1300), timed(1190)])).toBe(false);
      expect(hasSlowdown(cold, [timed(1300), timed(1210)])).toBe(true);
    });

    it("judges by bytes when only they are over the limit", () => {
      const bytes = (value: number) => timed(1000, 100, "a", value);
      const [cold] = compareRuns([bytes(1000)], [bytes(1100)], limits);
      expect(hasSlowdown(cold, [timed(5000, 100, "a", 1040)])).toBe(false);
      expect(hasSlowdown(cold, [timed(1000, 100, "a", 1060)])).toBe(true);
    });
  });

  describe("finding()", () => {
    const versions = { accepted: "a", tested: "c", run: "url" };
    const commit = { sha: "c", author: "Ada", title: "Change the board" };
    const slow = compareRuns([timed(1000)], [timed(1400)], limits).slice(0, 1);

    it("gives an action's measures, and the commits that can be the cause", () => {
      const causes = new Map([
        ["cold" as const, { after: "a", commits: ["c"] }],
      ]);
      expect(finding(versions, slow, limits, [commit], causes)).toEqual({
        benchmark: "Topics page",
        ...versions,
        slowdowns: [{
          action: "Open the board in a fresh browser",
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

    it("leaves out a cause that was not searched for", () => {
      const [slowdown] = finding(versions, slow, limits, [], new Map())
        .slowdowns;
      expect("cause" in slowdown).toBe(false);
    });
  });

  describe("commitsSince() and lastRelated()", () => {
    it("skip commits that cannot change the page's speed", async () => {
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
        expect(await commitsSince(root, accepted)).toEqual([
          { sha: first, author: "Ada", title: "Slower" },
          { sha: last, author: "Ada", title: "Faster" },
        ]);
        expect(await lastRelated(root, docs)).toBe(first);
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("table()", () => {
    it("returns two rows for each action and names those over the limit", () => {
      const text = table(compareRuns([timed(1000)], [timed(1200, 90)], limits));
      expect(text).toContain("| 1000 ms | 1200 ms | +20.0% (over the limit) |");
      expect(text).toContain("| Search | 100 ms | 90 ms | -10.0% |");
      expect(text).toContain(
        "| Search, socket bytes | 1000 B | 1000 B | +0.0% |",
      );
      expect(text.split("\n")).toHaveLength(12);
    });
  });
});
