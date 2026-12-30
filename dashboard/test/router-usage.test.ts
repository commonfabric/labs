import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  findings,
  humanBytes,
  lastHour,
  lastWritten,
  readUsage,
  totals,
  usageKey,
  usageTables,
} from "../router-usage.ts";
import {
  ceilingLine,
  HOUR_MS,
  line,
  report,
  settingsLine,
} from "./router-usage-reports.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 30 * 60_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";
const OTHER = "memory-router-other-cccc";

const read = (...rows: string[][]) => readUsage(rows);
const every = (...rows: string[][]) => ({ ...read(...rows), silent: [] });
const routersOf = (usage: ReturnType<typeof read>) =>
  usage.deployments.flatMap(({ routers }) => routers);

describe("router-usage", () => {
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
      ).toEqual([["memory-router-other", [OTHER]], ["memory-router-x", [
        A,
        B,
      ]]]);
      expect(routersOf(usage)[1].hours.map(({ hour }) => hour)).toEqual([
        HOUR,
        HOUR + HOUR_MS,
      ]);
      expect(usage.damaged).toEqual([]);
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
      const [written, labels, text] = report(
        A,
        HOUR,
        "everything",
        "requests",
        {
          max: 7,
        },
      );
      const plain = [written, labels, JSON.parse(`"${text}"`)];
      expect(totals(routersOf(read(plain)))[0].requests).toBe(7);
    });

    it("counts damaged lines and keeps the others", () => {
      const good = report(A, HOUR, "everything", "requests", { max: 600 });
      const written = Number(good[0]);
      const cut = [good[0], good[1], good[2].slice(0, 60)];
      const noNumber = report(A, HOUR, "everything", "requests", { max: null });
      const noScope = line(A, written, {
        event: "memory-router-usage-hour",
        hour: HOUR / 1000,
      });
      const noHost = [good[0], "{}", good[2]];
      const usage = read(cut, noNumber, good, noScope, noHost);
      expect(usage.damaged).toEqual(Array(4).fill(written));
      expect(totals(routersOf(usage))[0].requests).toBe(600);
    });
  });

  describe("readUsage() of hours", () => {
    it("counts an hour later than its line as damaged", () => {
      const early = (hour: number) => {
        const [, labels, text] = report(A, hour, "everything", "requests");
        return [String(HOUR), labels, text];
      };
      expect(read(early(HOUR)).damaged).toEqual([]);
      expect(read(early(HOUR + HOUR_MS)).damaged).toEqual([HOUR]);
      expect(read(early(1e16)).damaged).toEqual([HOUR]);
    });

    it("takes the last part's settings and time", () => {
      const first = report(A, HOUR, "everything", "requests", {
        settings: "refused",
      });
      const [, labels, text] = report(A, HOUR, "everything", "requests", {
        settings: "applied",
      });
      const [{ hours, settings }] = routersOf(
        read(first, [String(NOW), labels, text]),
      );
      expect(hours[0].written).toBe(NOW);
      expect(settings).toEqual({
        result: "applied",
        since: NOW,
        written: NOW,
      });
    });
  });

  describe("totals()", () => {
    it("says how much of the hour the least counted router counted", () => {
      const part = (host: string, covered_secs: number, max = 1) =>
        report(host, HOUR, "everything", "requests", { covered_secs, max });
      expect(
        totals(routersOf(read(part(A, 600), part(A, 900, 2), part(B, 3600)))),
      )
        .toMatchObject([{ covered: 1500 }]);
    });

    it("adds up parts that used different resources, once each", () => {
      const part = (covered_secs: number, ...resources: string[]) =>
        resources.map((resource) =>
          report(A, HOUR, "space", resource, { covered_secs })
        );
      const covered = (...rows: string[][]) =>
        totals(routersOf(read(...rows)))[0].covered;
      expect(covered(
        ...part(600, "requests", "bytes-to-client"),
        ...part(900, "bytes-from-client"),
      )).toBe(1500);
      expect(covered(
        ...part(600, "requests", "bytes-to-client"),
        report(A, HOUR, "space", "requests", { covered_secs: 600, max: 2 }),
      )).toBe(1200);
      const [first, second] = [
        part(600, "requests", "bytes-to-client"),
        part(900, "requests", "bytes-to-client"),
      ];
      expect(covered(first[0], second[0], first[1], second[1])).toBe(1500);
      const [, next] = totals(routersOf(read(
        report(A, HOUR, "space", "requests"),
        report(A, HOUR + HOUR_MS, "space", "bytes-to-client"),
      )));
      expect(next.covered).toBe(3600);
    });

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
          report(host, HOUR, "principal", "refusals", { scopes: 1 + index }),
          report(host, HOUR, "principal", "broken-streams", { scopes: 3 }),
        ]),
      );
      expect(totals(routersOf(usage))).toEqual([{
        hour: HOUR,
        covered: 3600,
        bytesToClients: 2000,
        bytesFromClients: 20,
        requests: 0,
        clients: 8,
        clientsLeast: 4,
        clientMedian: 6,
        clientP99: 50,
        clientMax: 61,
        keysPastLimit: 2,
        connectionsPastLimit: 10,
        addressesFailing: 4,
        signInsFailed: 21,
        troubled: {
          "refusals": { least: 2, of: 4 },
          "route-limit-refusals": { least: 0, of: 4 },
          "streams-refused-by-host": { least: 0, of: 4 },
          "broken-streams": { least: 3, of: 4 },
        },
        refused: { least: 2, of: 4 },
        busiestShare: 61 / 2000,
      }]);
    });
  });

  describe("lastHour()", () => {
    const clients = (...rows: string[][]) =>
      lastHour(routersOf(read(...rows)), NOW)?.clients;
    const of = (host: string, hour: number, scopes: number) =>
      report(host, hour, "principal", "requests", { scopes });

    it("counts a router that has not reported the newest hour yet", () => {
      expect(clients(of(B, HOUR - HOUR_MS, 500), of(A, HOUR, 11))).toBe(511);
    });

    it("leaves out the part of an hour in which a router stopped", () => {
      const stopped = [...of(B, HOUR - HOUR_MS, 10)];
      stopped[0] = String(HOUR - 30 * 60_000);
      expect(clients(stopped, of(A, HOUR - HOUR_MS, 10), of(A, HOUR, 10)))
        .toBe(10);
    });

    it("counts a router whose clock is a little ahead", () => {
      const early = [...of(B, HOUR - HOUR_MS, 10)];
      early[0] = String(HOUR - 2000);
      expect(clients(early, of(A, HOUR, 10))).toBe(20);
    });

    it("leaves out a router that stopped before", () => {
      expect(clients(of(B, HOUR - 2 * HOUR_MS, 500), of(A, HOUR, 11))).toBe(11);
    });

    it("prefers an hour that has ended to a part of the present one", () => {
      const part = line(A, NOW, {
        ...JSON.parse(JSON.parse(`"${of(A, HOUR + HOUR_MS, 1)[2]}"`)),
      });
      expect(clients(of(A, HOUR, 11), part)).toBe(11);
      expect(clients(part)).toBe(1);
    });

    it("counts clients that moved no bytes, and no other kind of scope", () => {
      const idle = [
        report(A, HOUR, "principal", "sign-ins", { scopes: 2 }),
        report(A, HOUR, "principal", "spaces-open-at-once", { scopes: 4 }),
        report(A, HOUR, "address", "sign-ins-failed", { scopes: 9 }),
        report(A, HOUR, "space", "requests", { scopes: 9 }),
      ];
      expect(clients(...idle)).toBe(4);
      expect(clients(...idle.slice(2))).toBe(0);
    });

    it("gives none without a report", () => {
      expect(clients()).toBeUndefined();
    });
  });

  describe("findings()", () => {
    const all = (...rows: string[][]) => findings(every(...rows), NOW);
    const found = (...rows: string[][]) =>
      all(...rows).map(({ kind, what }) => [kind, what]);

    it("finds nothing in use that is under every limit", () => {
      expect(found(
        report(A, HOUR, "principal", "requests", {
          max: 79,
          ceiling: 100,
          settings: "applied",
        }),
        report(A, HOUR, "principal", "bytes-to-client", { max: 1e12 }),
        report(A, HOUR, "address", "requests", { max: 1e12, ceiling: null }),
        report(A, HOUR, "principal", "connections-past-limit", { scopes: 0 }),
      )).toEqual([]);
    });

    it("warns of the largest of each scope near a ceiling", () => {
      const near = { max: 80, ceiling: 100 };
      expect(found(
        report(A, HOUR, "principal", "requests", near),
        report(A, HOUR, "address", "requests", near),
        report(A, HOUR, "space", "requests", near),
        report(A, HOUR, "everything", "requests", near),
      )).toEqual([
        ["near", "the busiest client used 80% of the limit on requests"],
        ["near", "the busiest address used 80% of the limit on requests"],
        ["near", "the busiest space used 80% of the limit on requests"],
        ["near", "all clients together used 80% of the limit on requests"],
      ]);
    });

    it("finds each limit that was passed", () => {
      expect(found(
        report(A, HOUR, "principal", "requests", { past_ceiling: 2 }),
        report(A, HOUR, "everything", "requests", { past_ceiling: 1 }),
        report(A, HOUR, "principal", "connections-past-limit", { scopes: 3 }),
      )).toEqual([
        ["past", "2 clients passed the limit on requests"],
        ["past", "all clients together passed the limit on requests"],
        ["past", "3 keys passed the limit on connections"],
      ]);
    });

    it("keeps what one part of an hour says is past a ceiling", () => {
      const past = { past_ceiling: 1, max: 9, ceiling: 5 };
      const rest = { max: 2, ceiling: 5 };
      for (const parts of [[past, rest], [rest, past]]) {
        expect(found(
          ...parts.map((part) => report(A, HOUR, "space", "requests", part)),
        )).toEqual([["past", "1 space passed the limit on requests"]]);
      }
    });

    it("keeps a passed limit for two hours, also after a newer report", () => {
      const past = { past_ceiling: 1 };
      const last = report(A, HOUR, "principal", "requests");
      const before = (hours: number) =>
        report(A, HOUR - hours * HOUR_MS, "principal", "requests", past);
      expect(found(before(1), last)).toHaveLength(1);
      expect(found(before(1))).toHaveLength(1);
      expect(found(before(2), last)).toEqual([]);
      expect(found(before(2))).toEqual([]);
    });

    it("finds a ceiling that everything passed, before any report says so", () => {
      const minutes = (count: number) => NOW - count * 60_000;
      const passed = [
        "past",
        "all clients together passed the limit on requests",
      ];
      expect(found(ceilingLine(A, HOUR + HOUR_MS, minutes(1)))).toEqual([
        passed,
      ]);
      expect(found(ceilingLine(A, HOUR, minutes(40)))).toEqual([passed]);
      expect(found(ceilingLine(A, HOUR - HOUR_MS, minutes(121)))).toEqual([]);
    });

    it("names a passed ceiling once, whichever lines say it", () => {
      expect(all(
        ceilingLine(A, HOUR, HOUR + 60_000),
        ceilingLine(A, HOUR, HOUR + 120_000),
        report(A, HOUR, "everything", "requests", { past_ceiling: 1 }),
      )).toEqual([{
        kind: "past",
        topic: "limit",
        what: "all clients together passed the limit on requests",
        router: A,
        hour: HOUR,
      }]);
    });

    it("finds uses that were not counted", () => {
      expect(found(
        report(A, HOUR, "principal", "requests", { uncounted: 2 }),
        report(A, HOUR, "space", "requests", { uncounted: 3 }),
      )).toEqual([["fault", "some use was not counted"]]);
    });

    describe("of settings files", () => {
      const said = (host: string, verdict: string, hoursAgo: number) =>
        settingsLine(host, verdict, NOW - hoursAgo * HOUR_MS);
      const hourly = (
        settings: string | null,
        hoursAgo: number,
        minutesAfterStart: number,
      ) => {
        const hour = HOUR - hoursAgo * HOUR_MS;
        const [, labels, text] = report(A, hour, "everything", "requests", {
          settings,
        });
        return [String(hour + minutesAfterStart * 60_000), labels, text];
      };
      const fault = (result: string) => [
        ["fault", `the settings file is ${result}`],
      ];

      it("follows what the router last said", () => {
        for (const result of ["refused", "unreadable", "unwatched"]) {
          expect(found(said(A, result, 0))).toEqual(fault(result));
          expect(found(said(A, result, 48))).toEqual(fault(result));
          expect(found(said(A, result, 48.1))).toEqual([]);
          expect(found(hourly("applied", 1, 61), hourly(result, 0, 61)))
            .toEqual(fault(result));
          expect(found(said(A, result, 40), said(A, "applied", 1)))
            .toEqual([]);
          expect(found(said(A, "applied", 60), said(A, result, 40)))
            .toEqual(fault(result));
        }
        expect(found(hourly(null, 0, 61))).toEqual([]);
      });

      it("lets a file arrive within an hour", () => {
        expect(found(said(A, "missing", 0.9))).toEqual([]);
        expect(found(said(A, "missing", 1))).toEqual(fault("missing"));
        expect(found(said(A, "missing", 7), hourly("missing", 0, 61)))
          .toEqual(fault("missing"));
        expect(found(said(A, "applied", 7), said(A, "missing", 6)))
          .toEqual(fault("missing"));
        expect(found(said(A, "applied", 7), said(A, "missing", 0.5)))
          .toEqual([]);
      });

      it("drops the word of a router that stopped, after two hours", () => {
        expect(found(hourly("refused", 9, 61))).toEqual(fault("refused"));
        expect(found(hourly("refused", 9, 58))).toEqual([]);
        expect(found(hourly("refused", 0, 58))).toEqual(fault("refused"));

        // A clock that is a little ahead, and a start after the stop.
        expect(found(hourly("refused", 9, 59.9))).toEqual(fault("refused"));
        const again = settingsLine(A, "refused", HOUR - 8 * HOUR_MS);
        expect(found(hourly("refused", 9, 58), again))
          .toEqual(fault("refused"));
      });

      it("drops the word of a router that was replaced, after two hours", () => {
        const replaced = (verdict: string, hoursAgo: number) => [
          said(B, "missing", hoursAgo),
          said(B, verdict, hoursAgo),
        ];
        expect(found(said(A, "refused", 9), ...replaced("applied", 8)))
          .toEqual([]);
        expect(found(said(A, "refused", 9), said(B, "applied", 8)))
          .toEqual([]);
        expect(found(said(A, "refused", 1.5), ...replaced("applied", 1)))
          .toEqual(fault("refused"));
        expect(found(said(A, "refused", 9), ...replaced("refused", 8)))
          .toHaveLength(2);
      });

      it("keeps it when a router that ran before takes the file", () => {
        const refused = said(A, "refused", 9);
        expect(found(said(B, "applied", 10), refused, said(B, "applied", 8)))
          .toEqual(fault("refused"));
        expect(found(refused, said(B, "refused", 8.9), said(B, "applied", 8)))
          .toEqual(fault("refused"));
        expect(found(
          refused,
          report(B, HOUR - 8 * HOUR_MS, "space", "requests"),
          said(B, "applied", 6),
        )).toEqual(fault("refused"));
        expect(found(refused, said(OTHER, "applied", 8)))
          .toEqual(fault("refused"));
      });
    });

    it("finds damaged lines of the last two hours", () => {
      const damaged = (
        hoursAgo: number,
      ) => [`${NOW - hoursAgo * HOUR_MS}`, "", ""];
      expect(found(damaged(3), damaged(2), damaged(1))).toEqual([
        ["fault", "damaged lines in the last two hours: 2"],
      ]);
      expect(found(damaged(3))).toEqual([]);
    });

    it("goes by the last part's ceiling", () => {
      const part = (numbers: Record<string, unknown>) =>
        report(A, HOUR, "space", "requests", numbers);
      const [large, small] = [part({ max: 90 }), part({ ceiling: 100 })];
      expect(found(large, small)).toHaveLength(1);
      expect(found(small, large)).toEqual([]);
    });

    it("orders by urgency and names the tables without a report", () => {
      const near = { max: 9, ceiling: 9, uncounted: 1 };
      const usage = {
        ...every(
          report(A, HOUR, "space", "bytes-to-client", near),
          report(B, HOUR, "space", "requests", { past_ceiling: 1 }),
        ),
        silent: ["p.d.t"],
      };
      const ordered = findings(usage, NOW);
      expect(ordered.map(({ kind }) => kind)).toEqual([
        "past",
        "near",
        "fault",
        "silent",
      ]);
      expect(ordered[3].what).toContain("p.d.t");
    });
  });

  describe("lastWritten()", () => {
    const written = HOUR + HOUR_MS + 60_000;

    it("gives the time of a deployment's newest report, and none without one", () => {
      expect(lastWritten(read(
        report(B, HOUR - HOUR_MS, "everything", "requests"),
        report(A, HOUR, "everything", "requests"),
      ))).toBe(written);
      expect(lastWritten(read())).toBeUndefined();
    });

    it("goes by the deployment that has been without a report for longest", () => {
      expect(lastWritten(read(
        report(OTHER, HOUR - 9 * HOUR_MS, "everything", "requests"),
        report(A, HOUR, "everything", "requests"),
      ))).toBe(written - 9 * HOUR_MS);
    });
  });

  describe("humanBytes()", () => {
    it("shows two or three digits and the unit", () => {
      expect([0, 999, 1000, 3_140_000, 99_500_000, 999_600_000].map(humanBytes))
        .toEqual(["0 B", "999 B", "1.0 kB", "3.1 MB", "100 MB", "1.0 GB"]);
    });
  });
});
