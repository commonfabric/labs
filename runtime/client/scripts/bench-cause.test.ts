import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { findCause } from "./bench-cause.ts";

describe("bench-cause", () => {
  describe("findCause()", () => {
    const commits = Array.from({ length: 44 }, (_, i) => "c" + i);
    const always = () => true;

    /** A timer for a slowdown that begins at `first`, and what it timed. */
    function slowFrom(first: number) {
      const timed: string[] = [];
      const slowness = (commit: string) => {
        timed.push(commit);
        return Promise.resolve([commits.indexOf(commit) >= first ? 1 : 0]);
      };
      return { timed, slowness, hasTime: always };
    }

    it("finds the commit wherever the slowdown begins", async () => {
      for (const [first, sha] of commits.entries()) {
        const search = slowFrom(first), check = slowFrom(first);
        const after = first ? commits[first - 1] : "a";
        expect(await findCause({ accepted: "a", commits }, search, check))
          .toEqual({ after, commits: [sha] });
        expect(search.timed.length).toBeLessThanOrEqual(6);
        expect(new Set(search.timed).size).toBe(search.timed.length);
        expect(check.timed).toEqual([after, sha]);
      }
    });

    it("only confirms when one commit follows the accepted version", async () => {
      const search = slowFrom(0), check = slowFrom(0);
      const range = { accepted: "a", commits: ["c0"] };
      expect(await findCause(range, search, check))
        .toEqual({ after: "a", commits: ["c0"] });
      expect(search.timed).toEqual([]);
      expect(check.timed).toEqual(["a", "c0"]);
    });

    it("times the last passing version first", async () => {
      const search = slowFrom(42);
      const range = { accepted: "a", commits, passed: "c40" };
      expect((await findCause(range, search, slowFrom(42))).commits)
        .toEqual(["c42"]);
      expect(search.timed[0]).toBe("c40");
      expect(search.timed.length).toBe(3);
    });

    it("finds an older cause when the last passing version is slow", async () => {
      const range = { accepted: "a", commits, passed: "c40" };
      expect((await findCause(range, slowFrom(5), slowFrom(5))).commits)
        .toEqual(["c5"]);
    });

    it("ignores a passing version outside the range", async () => {
      const range = { accepted: "a", commits, passed: "elsewhere" };
      expect((await findCause(range, slowFrom(5), slowFrom(5))).commits)
        .toEqual(["c5"]);
    });

    it("gives the remaining range when time runs out", async () => {
      const search = slowFrom(30), check = slowFrom(30);
      const cause = await findCause(
        { accepted: "a", commits },
        { ...search, hasTime: () => search.timed.length < 2 },
        check,
      );
      expect(cause).toEqual({
        after: "c21",
        commits: commits.slice(22, 33),
        unresolved: "The time for the search ran out.",
      });
      expect(check.timed).toEqual([]);
    });

    it("gives the remaining range when a version cannot be timed", async () => {
      const slowness = () => Promise.reject(new Error("does not build"));
      const cause = await findCause(
        { accepted: "a", commits },
        { slowness, hasTime: always },
        slowFrom(30),
      );
      expect(cause).toEqual({
        after: "a",
        commits,
        unresolved: "Version c21 could not be timed.",
      });
    });

    it("gives the whole range when a second timing differs", async () => {
      const range = { accepted: "a", commits };
      for (const first of [29, 31]) {
        expect(await findCause(range, slowFrom(30), slowFrom(first))).toEqual({
          after: "a",
          commits,
          unresolved: "The search ended at c30, but a second timing did not " +
            "show that it caused most of the slowdown.",
        });
      }
    });

    it("gives the whole range when the version before is slow in any measure", async () => {
      const cause = await findCause(
        { accepted: "a", commits },
        slowFrom(30),
        {
          slowness: (commit) =>
            Promise.resolve(commit === "c30" ? [1, 1] : [0, 0.6]),
          hasTime: always,
        },
      );
      expect(cause.commits).toEqual(commits);
      expect(cause.unresolved).toContain("The search ended at c30");
    });

    describe("when each version has a part of the slowdown", () => {
      /** Finds the cause when `parts` gives each version's slowness. */
      const causeOf = (...parts: number[][]) => {
        const range = parts.map((_, i) => "c" + i);
        const timer = {
          slowness: (commit: string) =>
            Promise.resolve(parts[range.indexOf(commit)] ?? [0]),
          hasTime: always,
        };
        return findCause({ accepted: "a", commits: range }, timer, timer);
      };

      it("gives the whole range when several small slowdowns add up", async () => {
        const { commits, unresolved } = await causeOf([0.3], [0.45], [0.7], [
          1,
        ]);
        expect(commits.length).toBe(4);
        expect(unresolved).toContain("The search ended at c2");
      });

      it("finds a commit that adds most of the slowdown to a smaller one", async () => {
        expect(await causeOf([0.2], [0.3], [0.9], [1]))
          .toEqual({ after: "c1", commits: ["c2"] });
      });

      it("compares each measure with itself", async () => {
        expect((await causeOf([0, 0.4], [0.6, 0.4], [1, 1])).unresolved)
          .toBeUndefined();
        expect((await causeOf([0.3, 0], [0.6, 0.45], [1, 1])).unresolved)
          .toContain("The search ended at c1");
      });
    });

    it("gives the commit as unconfirmed when no time is left to confirm it", async () => {
      const check = slowFrom(30);
      const cause = await findCause(
        { accepted: "a", commits },
        slowFrom(30),
        { ...check, hasTime: () => check.timed.length < 1 },
      );
      expect(cause).toEqual({
        after: "c29",
        commits: ["c30"],
        unresolved:
          "The search ended at c30, but no time was left to confirm " +
          "it.",
      });
    });

    it("gives the commit as unconfirmed when a version cannot be timed again", async () => {
      const slowness = () => Promise.reject(new Error("no space left"));
      const cause = await findCause(
        { accepted: "a", commits },
        slowFrom(30),
        { slowness, hasTime: always },
      );
      expect(cause).toEqual({
        after: "c29",
        commits: ["c30"],
        unresolved:
          "The search ended at c30, but c29 could not be timed again.",
      });
    });

    it("throws when no commit follows the accepted version", async () => {
      const range = { accepted: "a", commits: [] };
      await expect(findCause(range, slowFrom(0), slowFrom(0)))
        .rejects.toThrow("No commits");
    });
  });
});
