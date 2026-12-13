import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import * as chat from "./fabrichat.ts";
import { type ParityMap, runParity, validateParityMap } from "./harness.ts";
import * as home from "./home.ts";
import * as poll from "./lunch-poll.ts";
import { build } from "./test/native.ts";
import * as topics from "./topics.ts";

const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";
describe("parity", () => {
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
  describe("installed rewrites", () => {
    let dir: string;
    let bin: string;
    beforeAll(async () => {
      if (!native) return;
      const target = fromFileUrl(
        new URL("../../../runtime/core/target/", import.meta.url),
      );
      await Deno.mkdir(target, { recursive: true });
      dir = await Deno.makeTempDir({ dir: target, prefix: "parity-" });
      bin = await build(dir);
    });
    afterAll(async () => {
      if (dir) await Deno.remove(dir, { recursive: true });
    });
    for (
      const [path, { scenario, decisions }] of Object.entries({
        "apps/lunch-poll": poll,
        "apps/topics": topics,
        "system/fabrichat": chat,
        "system/home": home,
      })
    ) {
      it("checks " + path + " through evaluation and delivered gestures", {
        ignore: !native,
      }, async () => {
        // deno-lint-ignore cf-imports/no-inline-module-import -- Only the native lane can load TypeScript and the original suites.
        const { originals } = await import("./test/inventory.ts");
        // deno-lint-ignore cf-imports/no-inline-module-import -- The compiler needs environment access in the native lane.
        const { counterpart } = await import("./test/scenarios.ts");
        const ids = originals(path);
        expect(decisions.some((d) => d.status === "covered")).toBe(true);
        await runParity(
          ids,
          decisions,
          new Map([[scenario, counterpart(path, bin)]]),
        );
      });
    }
  });
});
