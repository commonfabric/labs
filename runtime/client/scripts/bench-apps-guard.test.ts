import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type AppName,
  apps,
  type AppTimes,
  dataName,
  steps,
} from "./bench-apps.ts";
import { appsBenchmark, appsRun, visitRun } from "./bench-apps-guard.ts";
import { visitSteps, type VisitTimes } from "./bench-first-visit.ts";

describe("bench-apps-guard", () => {
  const benchmark = appsBenchmark({ ms: 10, bytes: 5 }, 3, "unused");
  const samples = [5, 1, 3].map((n) => ({ ms: n, bytes: 100 * n }));
  const times = Object.fromEntries(
    (Object.keys(apps) as AppName[]).map((name) => [
      name,
      Object.fromEntries(steps.map((step) => [step, samples])),
    ]),
  ) as AppTimes;

  const visits = Object.fromEntries(
    visitSteps.map((step) => [step, samples]),
  ) as VisitTimes;

  describe("appsRun()", () => {
    it("returns the middle time and byte count of every step of the apps", () => {
      const { data, values } = appsRun(times);
      expect(data).toBe(dataName);
      expect(Object.keys(values)).toHaveLength(
        Object.keys(apps).length * steps.length,
      );
      for (const value of Object.values(values)) {
        expect(value).toEqual({ ms: 3, bytes: 300 });
      }
    });
  });

  describe("visitRun()", () => {
    it("returns the middle time and byte count of every step of a visit", () => {
      const { data, values } = visitRun(visits);
      expect(data).toBe(dataName);
      expect(Object.keys(values)).toHaveLength(visitSteps.length);
      for (const value of Object.values(values)) {
        expect(value).toEqual({ ms: 3, bytes: 300 });
      }
    });
  });

  describe("appsBenchmark()", () => {
    it("compares every step of the apps and of a first visit", () => {
      expect(Object.keys(benchmark.actions)).toEqual([
        ...Object.keys(appsRun(times).values),
        ...Object.keys(visitRun(visits).values),
      ]);
    });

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
