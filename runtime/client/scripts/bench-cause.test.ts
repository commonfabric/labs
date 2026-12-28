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
      const isSlow = (commit: string) => {
        timed.push(commit);
        return Promise.resolve(commits.indexOf(commit) >= first);
      };
      return { timed, isSlow, hasTime: always };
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
      const isSlow = () => Promise.reject(new Error("does not build"));
      const cause = await findCause(
        { accepted: "a", commits },
        { isSlow, hasTime: always },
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
      expect(await findCause(range, slowFrom(30), slowFrom(29))).toEqual({
        after: "a",
        commits,
        unresolved: "The search ended at c30, but c29 was slow when it was " +
          "timed again.",
      });
      expect(await findCause(range, slowFrom(30), slowFrom(31))).toEqual({
        after: "a",
        commits,
        unresolved: "The search ended at c30, but c30 was fast when it was " +
          "timed again.",
      });
    });

    it("gives the whole range when no time is left to confirm the commit", async () => {
      const check = slowFrom(30);
      const cause = await findCause(
        { accepted: "a", commits },
        slowFrom(30),
        { ...check, hasTime: () => check.timed.length < 1 },
      );
      expect(cause).toEqual({
        after: "a",
        commits,
        unresolved:
          "The search ended at c30, but no time was left to confirm " +
          "it.",
      });
    });

    it("gives the whole range when a version cannot be timed again", async () => {
      const isSlow = () => Promise.reject(new Error("no space left"));
      const cause = await findCause(
        { accepted: "a", commits },
        slowFrom(30),
        { isSlow, hasTime: always },
      );
      expect(cause).toEqual({
        after: "a",
        commits,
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
