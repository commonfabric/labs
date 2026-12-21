import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { type Counterpart, runParity } from "./harness.ts";
import { build } from "./test/native.ts";
import { patternTests } from "./test/patterns.ts";
import { suites } from "./test/suites.ts";

const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";
describe("parity", () => {
  it("checks rewrite functions and controls through `cf test`", {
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
