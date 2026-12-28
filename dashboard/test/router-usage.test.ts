import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  findings,
  humanBytes,
  lastWritten,
  readUsage,
  totals,
  usageKey,
  usageTables,
} from "../router-usage.ts";
import { HOUR_MS, line, report } from "./router-usage-reports.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 30 * 60_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";
const OTHER = "memory-router-other-cccc";

/** What `readUsage` makes of `rows`, given oldest first. */
const read = (...rows: string[][]) => readUsage(rows.toReversed());
const routersOf = (usage: ReturnType<typeof read>) =>
  usage.deployments.flatMap(({ routers }) => routers);

describe("usageTables()", () => {
  it("splits the names at commas", () => {
    expect(usageTables("p-1.d_a.t, p-1.d_b.t,")).toEqual([
      "p-1.d_a.t",
      "p-1.d_b.t",
    ]);
  });

  it("gives none for a variable that is not set", () => {
    expect(usageTables(undefined)).toEqual([]);
  });

  it("refuses a name that is not a table's", () => {
    for (const name of ["p.d", "p.d.t` WHERE true --", "p.d.t.u"]) {
      expect(() => usageTables(name)).toThrow("no table");
    }
  });
});

describe("readUsage()", () => {
  it("groups the routers of a deployment and orders their hours", () => {
    const usage = read(
      report(B, HOUR, "everything", "requests"),
      report(OTHER, HOUR, "everything", "requests"),
      report(A, HOUR + HOUR_MS, "everything", "requests"),
      report(A, HOUR, "everything", "requests"),
    );
    expect(
      usage.deployments.map(({ name, routers }) => [
        name,
        routers.map((router) => router.name),
      ]),
    ).toEqual([["memory-router-other", [OTHER]], ["memory-router-x", [A, B]]]);
    expect(routersOf(usage)[1].hours.map(({ hour }) => hour)).toEqual([
      HOUR,
      HOUR + HOUR_MS,
    ]);
    expect(usage.damaged).toBe(0);
  });

  it("adds up the parts of an hour for bytes and requests of everything", () => {
    const usage = read(
      report(A, HOUR, "everything", "requests", { max: 600, scopes: 1 }),
      report(A, HOUR, "everything", "requests", { max: 500, scopes: 1 }),
      report(A, HOUR, "everything", "spaces-opened", { max: 300 }),
      report(A, HOUR, "everything", "spaces-opened", { max: 299 }),
      report(A, HOUR, "principal", "requests", { max: 70, uncounted: 2 }),
      report(A, HOUR, "principal", "requests", { max: 80, uncounted: 3 }),
    );
    const [{ usage: hour }] = routersOf(usage)[0].hours;
    expect(hour.get(usageKey("everything", "requests"))?.max).toBe(1100);
    expect(hour.get(usageKey("everything", "spaces-opened"))?.max).toBe(300);
    expect(hour.get(usageKey("principal", "requests"))).toMatchObject({
      max: 80,
      uncounted: 5,
    });
  });

  it("counts a line that is stored twice once", () => {
    const row = report(A, HOUR, "everything", "requests", { max: 600 });
    expect(totals(routersOf(read(row, row)))[0].requests).toBe(600);
  });

  it("reads a line whose quotation marks have no backslash", () => {
    const [written, labels, text] = report(A, HOUR, "everything", "requests", {
      max: 7,
    });
    const plain = [written, labels, JSON.parse(`"${text}"`)];
    expect(totals(routersOf(read(plain)))[0].requests).toBe(7);
  });

  it("counts damaged lines and keeps the others", () => {
    const good = report(A, HOUR, "everything", "requests", { max: 600 });
    const cut = [good[0], good[1], good[2].slice(0, 60)];
    const noNumber = report(A, HOUR, "everything", "requests", { max: null });
    const noScope = line(A, NOW, {
      event: "memory-router-usage-hour",
      hour: HOUR / 1000,
    });
    const noHost = [good[0], "{}", good[2]];
    const usage = read(cut, noNumber, good, noScope, noHost);
    expect(usage.damaged).toBe(4);
    expect(totals(routersOf(usage))[0].requests).toBe(600);
  });
});

describe("totals()", () => {
  it("adds up what adds up and takes the highest of the rest", () => {
    const usage = read(
      ...[A, B].flatMap((host, index) => [
        report(host, HOUR, "everything", "bytes-to-client", { max: 1000 }),
        report(host, HOUR, "everything", "bytes-from-client", { max: 10 }),
        report(host, HOUR, "principal", "bytes-to-client", {
          scopes: 3,
          median: 5 + index,
          p99: 50 - index,
          max: 60 + index,
        }),
        report(host, HOUR, "principal", "requests", { scopes: 4 }),
        report(host, HOUR, "principal", "connections-past-limit", {
          scopes: 1,
          max: 9 + index,
        }),
        report(host, HOUR, "address", "sign-ins-failed", {
          scopes: 2,
          max: 20 + index,
        }),
      ]),
    );
    expect(totals(routersOf(usage))).toEqual([{
      hour: HOUR,
      bytesToClients: 2000,
      bytesFromClients: 20,
      requests: 0,
      clients: 8,
      clientMedian: 6,
      clientP99: 50,
      clientMax: 61,
      keysPastLimit: 2,
      connectionsPastLimit: 10,
      addressesFailing: 4,
      signInsFailed: 21,
    }]);
  });
});

describe("findings()", () => {
  const found = (...rows: string[][]) =>
    findings(read(...rows), NOW).map(({ status, what }) => [status, what]);

  it("finds nothing in use that is under every limit", () => {
    expect(found(
      report(A, HOUR, "principal", "requests", { max: 79, ceiling: 100 }),
      report(A, HOUR, "principal", "bytes-to-client", { max: 1e12 }),
      report(A, HOUR, "principal", "connections-past-limit", { scopes: 0 }),
    )).toEqual([]);
  });

  it("warns of a client near a ceiling, and of no other scope", () => {
    expect(found(
      report(A, HOUR, "principal", "requests", { max: 80, ceiling: 100 }),
      report(A, HOUR, "address", "requests", { max: 99, ceiling: 100 }),
    )).toEqual([[
      "warn",
      "the busiest client is at 80% of the ceiling on requests",
    ]]);
  });

  it("finds each limit that was passed", () => {
    expect(found(
      report(A, HOUR, "principal", "requests", { past_ceiling: 2 }),
      report(A, HOUR, "everything", "requests", { past_ceiling: 1 }),
      report(A, HOUR, "principal", "connections-past-limit", { scopes: 3 }),
    )).toEqual([
      ["bad", "2 of scope principal passed the ceiling on requests"],
      ["bad", "all clients together passed the ceiling on requests"],
      ["bad", "3 past the limit on connections"],
    ]);
  });

  it("looks at each router's last hour alone, for two hours", () => {
    const past = { past_ceiling: 1 };
    const before = report(A, HOUR - HOUR_MS, "principal", "requests", past);
    const last = report(A, HOUR, "principal", "requests");
    expect(found(before, last)).toEqual([]);
    expect(found(before)).toHaveLength(1);
    expect(found(report(A, HOUR - 2 * HOUR_MS, "principal", "requests", past)))
      .toEqual([]);
  });

  it("finds a ceiling that everything passed in the present hour", () => {
    const passed = (hour: number) =>
      line(A, NOW, {
        event: "memory-router-usage-ceiling",
        hour: hour / 1000,
        scope: "everything",
        scope_hash: null,
        resource: "requests",
        ceiling: 5,
        used: 6,
      });
    expect(found(passed(HOUR + HOUR_MS))).toEqual([[
      "bad",
      "all clients together passed a ceiling",
    ]]);
    expect(found(passed(HOUR))).toEqual([]);
  });
});

describe("lastWritten()", () => {
  it("gives the time of the newest report, and none without one", () => {
    expect(lastWritten(read(
      report(A, HOUR, "everything", "requests"),
      report(B, HOUR - HOUR_MS, "everything", "requests"),
    ))).toBe(HOUR + HOUR_MS + 60_000);
    expect(lastWritten(read())).toBeUndefined();
  });
});

describe("humanBytes()", () => {
  it("shows two or three digits and the unit", () => {
    expect([0, 999, 1000, 3_140_000, 99_500_000, 999_600_000].map(humanBytes))
      .toEqual(["0 B", "999 B", "1.0 kB", "3.1 MB", "100 MB", "1.0 GB"]);
  });
});
