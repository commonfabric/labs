import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { type AppName, apps, type AppTimes, steps } from "./bench-apps.ts";
import {
  appsBenchmark,
  appsRun,
  visitRun,
  writersRun,
} from "./bench-apps-guard.ts";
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

  const runs = [
    appsRun(times),
    visitRun(visits),
    writersRun("votes", { saved: samples, seen: samples }),
    writersRun("messages", { sent: samples, seen: samples }),
    writersRun("edits", { saved: samples, seen: samples }),
  ];

  describe("appsRun(), visitRun() and writersRun()", () => {
    it("name the same data, since the guard compares only such runs", () => {
      expect(new Set(runs.map(({ data }) => data)).size).toBe(1);
    });

    it("return the middle time and byte count of every step", () => {
      const values = runs.flatMap((run) => Object.values(run.values));
      expect(values).toHaveLength(
        Object.keys(apps).length * steps.length + visitSteps.length + 6,
      );
      for (const value of values) {
        expect(value).toEqual({ ms: 3, bytes: 300 });
      }
    });
  });

  describe("appsBenchmark()", () => {
    it("compares every step of the apps, a first visit and the writes", () => {
      expect(Object.keys(benchmark.actions))
        .toEqual(runs.flatMap(({ values }) => Object.keys(values)));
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
