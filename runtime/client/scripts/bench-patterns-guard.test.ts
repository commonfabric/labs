import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  chooseVersion,
  describeChoice,
  patternsBenchmark,
  patternsRun,
} from "./bench-patterns-guard.ts";

describe("bench-patterns-guard", () => {
  describe("patternsRun()", () => {
    const timing = (medianMs: number) => ({ medianMs, avgMs: 100 });
    const pattern = (entry: string, ms: number) => ({
      entry,
      planHash: "a",
      compile: timing(ms),
      check: timing(ms + 1),
      install: timing(ms + 2),
    });
    const small = pattern("apps/bookmarks/main.tsx", 5);
    const large = pattern("system/fabrichat/main.tsx", 30);

    it("returns the median of each action of the comparison", () => {
      const { values } = patternsRun(
        JSON.stringify({ patterns: { small, large } }),
      );
      expect(Object.keys(values))
        .toEqual(Object.keys(patternsBenchmark(10, "/patterns").actions));
      expect(values["install a large pattern, system/fabrichat/main.tsx"])
        .toEqual({ ms: 32 });
    });

    it("throws when a step is missing", () => {
      const { check: _, ...rest } = large;
      expect(() =>
        patternsRun(JSON.stringify({ patterns: { small, large: rest } }))
      ).toThrow("check");
    });
  });

  describe("chooseVersion()", () => {
    /** Refuses every version but `accepted`, and records those it is asked. */
    const refusals = (accepted: string[]) => {
      const asked: string[] = [];
      const refusalOf = (commit: string) => {
        asked.push(commit);
        return Promise.resolve(
          accepted.includes(commit) ? undefined : "refused " + commit,
        );
      };
      return { asked, refusalOf };
    };

    it("keeps the first version when its patterns are accepted", async () => {
      const { asked, refusalOf } = refusals(["a", "c"]);
      expect(await chooseVersion(["a", "b", "c"], refusalOf))
        .toEqual({ commit: "a", refusal: undefined });
      expect(asked).toEqual(["a"]);
    });

    it("returns the oldest accepted version and why the first is refused", async () => {
      const { asked, refusalOf } = refusals(["c", "d"]);
      expect(await chooseVersion(["a", "b", "c", "d"], refusalOf))
        .toEqual({ commit: "c", refusal: "refused a" });
      expect(asked).toEqual(["a", "b", "c"]);
    });

    it("returns no version when all are refused", async () => {
      expect(await chooseVersion(["a", "b"], refusals([]).refusalOf))
        .toEqual({ refusal: "refused a" });
    });
  });

  describe("describeChoice()", () => {
    it("returns nothing when the first version is used", () => {
      expect(describeChoice("a", { commit: "a" })).toBeUndefined();
    });

    it("names the replacement and the compiler's message", () => {
      const note = describeChoice("aaa", { commit: "bbb", refusal: "x.tsx:1" });
      expect(note).toContain("was replaced for this run");
      expect(note).toContain("The comparison uses bbb instead");
      expect(note).toContain("x.tsx:1");
    });

    it("says that nothing was compared when there is no replacement", () => {
      const note = describeChoice("aaa", { refusal: "x.tsx:1" });
      expect(note).toContain("were not compared");
      expect(note).toContain("x.tsx:1");
    });
  });

  describe("patternsBenchmark()", () => {
    it("runs both versions together four times", () => {
      expect(patternsBenchmark(10, "/patterns").order).toEqual({ rounds: 4 });
    });
  });
});
