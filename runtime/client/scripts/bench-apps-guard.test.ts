import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type AppName,
  apps,
  type AppTimes,
  dataName,
  steps,
} from "./bench-apps.ts";
import { appsBenchmark, appsRun } from "./bench-apps-guard.ts";

describe("bench-apps-guard", () => {
  const benchmark = appsBenchmark({ ms: 10, bytes: 5 }, 3, "unused");
  const samples = [5, 1, 3].map((n) => ({ ms: n, bytes: 100 * n }));
  const times = Object.fromEntries(
    (Object.keys(apps) as AppName[]).map((name) => [
      name,
      Object.fromEntries(steps.map((step) => [step, samples])),
    ]),
  ) as AppTimes;

  describe("appsRun()", () => {
    it("returns the middle time and byte count of every compared action", () => {
      const { data, values } = appsRun(times);
      expect(data).toBe(dataName);
      expect(Object.keys(values)).toEqual(Object.keys(benchmark.actions));
      for (const value of Object.values(values)) {
        expect(value).toEqual({ ms: 3, bytes: 300 });
      }
    });
  });

  describe("appsBenchmark()", () => {
    it("describes each action in words of its own", () => {
      const names = Object.values(benchmark.actions);
      expect(new Set(names).size).toBe(names.length);
    });

    it("calls the second page of a Home another device", () => {
      expect(benchmark.actions["home.other"]).toContain("another device");
      expect(benchmark.actions["lunchPoll.other"]).toContain("another person");
    });
  });
});
