import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { type AppName, apps, type AppTimes, steps } from "./bench-apps.ts";
import {
  appsBenchmark,
  appsRun,
  visitRun,
  watchersRun,
  writersRun,
} from "./bench-apps-guard.ts";
import { visitSteps, type VisitTimes } from "./bench-first-visit.ts";
import { watcherCounts } from "./bench-watchers.ts";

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

  const watched = (samples: { ms: number; bytes: number }[]) =>
    watcherCounts.map((watchers) => ({
      watchers,
      saved: samples,
      seen: samples,
    }));

  const runs = [
    appsRun(times),
    visitRun(visits),
    writersRun("votes", { saved: samples, seen: samples }),
    writersRun("messages", { sent: samples, seen: samples }),
    writersRun("edits", { saved: samples, seen: samples }),
    watchersRun([watched(samples), watched(samples)]),
  ];

  describe("appsRun(), visitRun(), writersRun() and watchersRun()", () => {
    it("name the same data, since the guard compares only such runs", () => {
      expect(new Set(runs.map(({ data }) => data)).size).toBe(1);
    });

    it("return the middle time and byte count of every step", () => {
      const values = runs.flatMap((run) => Object.values(run.values));
      expect(values).toHaveLength(
        Object.keys(apps).length * steps.length + visitSteps.length + 6 +
          watcherCounts.length * 2,
      );
      for (const value of values) {
        expect(value).toEqual({ ms: 3, bytes: 300 });
      }
    });
  });

  describe("watchersRun()", () => {
    it("averages the middles of the servers", () => {
      const slower = samples.map(({ ms, bytes }) => ({ ms: ms + 2, bytes }));
      const { values } = watchersRun([watched(samples), watched(slower)]);
      for (const value of Object.values(values)) {
        expect(value).toEqual({ ms: 4, bytes: 300 });
      }
    });
  });

  describe("appsBenchmark()", () => {
    it("compares every step of the apps, a first visit, the writes and the watchers", () => {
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
