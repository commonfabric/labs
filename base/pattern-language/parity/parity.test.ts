import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import * as chat from "./fabrichat.ts";
import {
  type Counterpart,
  type ParityMap,
  runParity,
  validateParityMap,
} from "./harness.ts";
import * as home from "./home.ts";
import * as poll from "./lunch-poll.ts";
import { build } from "./test/native.ts";
import { patternTests } from "./test/patterns.ts";
import * as topics from "./topics.ts";

const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";
describe("parity", () => {
  const suites = Object.entries({
    "system/fabrichat": chat,
    "apps/topics": topics,
    "system/home": home,
    "apps/lunch-poll": poll,
  });
  const cases = ["original"];
  const map: ParityMap = [{
    originalTest: "original",
    status: "covered",
    counterpart: "trace",
  }];
  it("rejects an unmapped original, a stale entry and duplicate decisions", () => {
    const passes = new Map([[
      "trace",
      new Set(["plain", "rendered"] as const),
    ]]);
    expect(() => validateParityMap(cases, [], passes)).toThrow("Unmapped");
    expect(() => validateParityMap(["renamed"], map, passes)).toThrow(
      "Unknown",
    );
    expect(() => validateParityMap(cases, [...map, ...map], passes)).toThrow(
      "duplicate",
    );
  });
  it("requires a reason for a dropped behavior", () => {
    expect(() =>
      validateParityMap(cases, [{
        originalTest: "original",
        status: "dropped",
        reason: " ",
      }], new Map())
    ).toThrow("reason");
  });
  it("requires both routes to have passed for the named counterpart", async () => {
    for (const routes of [[], ["plain"], ["rendered"]] as const) {
      expect(() =>
        validateParityMap(
          cases,
          map,
          new Map([["trace", new Set<"plain" | "rendered">(routes)]]),
        )
      ).toThrow("Missing passing");
    }
    await expect(runParity(cases, map, new Map())).rejects.toThrow(
      "Missing passing",
    );
    const ran: string[] = [];
    await expect(runParity(
      cases,
      map,
      new Map([["trace", {
        plain() {
          ran.push("plain");
        },
        rendered() {
          ran.push("rendered");
          throw new Error("rejected");
        },
      }]]),
    )).rejects.toThrow("failed in rendered");
    expect(ran).toEqual(["plain", "rendered"]);
  });
  it("checks rewrite functions and controls through `cf-row test`", {
    ignore: !native,
  }, async () => {
    const expected = suites.flatMap(([, { decisions }]) => {
      const names = decisions.flatMap((entry) =>
        entry.status === "covered" && entry.patternTest
          ? [entry.patternTest]
          : []
      );
      expect(names.length).toBeGreaterThan(0);
      return names;
    });
    const report = await patternTests();
    expect(report.seed).toBe(42);
    expect(report.kind).toBe("Passed");
    expect(report.tests.filter((t) => t.passed).map((t) => t.name).sort())
      .toEqual(expected.sort());
  });
  describe("installed rewrites", () => {
    let dir: string;
    let results: PromiseSettledResult<Map<string, Counterpart>>[];
    beforeAll(async () => {
      if (!native) return;
      const target = fromFileUrl(
        new URL("../../../runtime/core/target/", import.meta.url),
      );
      await Deno.mkdir(target, { recursive: true });
      dir = await Deno.makeTempDir({ dir: target, prefix: "parity-" });
      const bin = await build(dir);
      // Each trace has its own server and database. Wait for every server
      // to shut down before cleaning up the shared native executable.
      // deno-lint-ignore cf-imports/no-inline-module-import -- The compiler needs environment access in the native lane.
      const { counterparts } = await import("./test/scenarios.ts");
      results = await Promise.allSettled(
        suites.map(([path]) => counterparts(path, bin)),
      );
    });
    afterAll(async () => {
      if (dir) await Deno.remove(dir, { recursive: true });
    });
    for (const [index, [path, { decisions }]] of suites.entries()) {
      it("checks " + path + " through evaluation and delivered gestures", {
        ignore: !native,
      }, async () => {
        // deno-lint-ignore cf-imports/no-inline-module-import -- Only the native lane can load TypeScript and the original suites.
        const { originals } = await import("./test/inventory.ts");
        const result = results[index];
        if (result.status === "rejected") throw result.reason;
        const names = decisions.flatMap((d) =>
          d.status === "covered" ? [d.counterpart] : []
        );
        expect(names.length).toBeGreaterThan(0);
        expect(names.sort()).toEqual([...result.value.keys()].sort());
        await runParity(originals(path), decisions, result.value);
      });
    }
  });
});
