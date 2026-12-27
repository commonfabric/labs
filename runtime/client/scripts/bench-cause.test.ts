import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { findCause } from "./bench-cause.ts";

describe("bench-cause", () => {
  describe("findCause()", () => {
    const commits = Array.from({ length: 44 }, (_, i) => "c" + i);
    const always = () => true;

    /** A probe for a slowdown that begins at `first`, and what it timed. */
    function slowFrom(first: number) {
      const timed: string[] = [];
      const isSlow = (commit: string) => {
        timed.push(commit);
        return Promise.resolve(commits.indexOf(commit) >= first);
      };
      return { timed, isSlow };
    }

    it("finds the commit wherever the slowdown begins", async () => {
      for (const [first, sha] of commits.entries()) {
        const { timed, isSlow } = slowFrom(first);
        expect(await findCause({ accepted: "a", commits }, isSlow, always))
          .toEqual({
            after: first ? commits[first - 1] : "a",
            commits: [sha],
          });
        expect(timed.length).toBeLessThanOrEqual(6);
        expect(new Set(timed).size).toBe(timed.length);
      }
    });

    it("times nothing when one commit follows the accepted version", async () => {
      const { timed, isSlow } = slowFrom(0);
      const range = { accepted: "a", commits: ["c0"] };
      expect(await findCause(range, isSlow, always))
        .toEqual({ after: "a", commits: ["c0"] });
      expect(timed).toEqual([]);
    });

    it("times the last passing version first", async () => {
      const { timed, isSlow } = slowFrom(42);
      const range = { accepted: "a", commits, passed: "c40" };
      expect((await findCause(range, isSlow, always)).commits).toEqual(["c42"]);
      expect(timed[0]).toBe("c40");
      expect(timed.length).toBe(3);
    });

    it("finds an older cause when the last passing version is slow", async () => {
      const { isSlow } = slowFrom(5);
      const range = { accepted: "a", commits, passed: "c40" };
      expect((await findCause(range, isSlow, always)).commits).toEqual(["c5"]);
    });

    it("ignores a passing version outside the range", async () => {
      const { isSlow } = slowFrom(5);
      const range = { accepted: "a", commits, passed: "elsewhere" };
      expect((await findCause(range, isSlow, always)).commits).toEqual(["c5"]);
    });

    it("gives the remaining range when time runs out", async () => {
      const { timed, isSlow } = slowFrom(30);
      const cause = await findCause(
        { accepted: "a", commits },
        isSlow,
        () => timed.length < 2,
      );
      expect(cause).toEqual({
        after: "c21",
        commits: commits.slice(22, 33),
        unresolved: "The time for the search ran out.",
      });
    });

    it("gives the remaining range when a version cannot be timed", async () => {
      const cause = await findCause(
        { accepted: "a", commits },
        () => Promise.reject(new Error("does not build")),
        always,
      );
      expect(cause).toEqual({
        after: "a",
        commits,
        unresolved: "Version c21 could not be timed.",
      });
    });

    it("throws when no commit follows the accepted version", async () => {
      const { isSlow } = slowFrom(0);
      await expect(findCause({ accepted: "a", commits: [] }, isSlow, always))
        .rejects.toThrow("No commits");
    });
  });
});
