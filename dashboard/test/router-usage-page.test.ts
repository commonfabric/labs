import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { routerUsagePage } from "../router-usage-page.ts";
import { readUsage } from "../router-usage.ts";
import { HOUR_MS, line, report } from "./router-usage-reports.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";

const page = (...rows: string[][]) =>
  routerUsagePage(readUsage(rows.toReversed()), NOW);

describe("routerUsagePage()", () => {
  it("draws every chart for the deployment and for each router", () => {
    const { body, status, head } = page(
      report(A, HOUR, "everything", "requests", { settings: "applied" }),
      report(B, HOUR, "everything", "requests"),
    );
    expect(body.match(/<figure>/g)).toHaveLength(3 * 6);
    expect(body).toContain(`${A}<small>last report 25m ago, on the hour from `);
    expect(body.match(/, settings applied/g)).toHaveLength(1);
    expect(body).toContain("<b>requests</b><span>highest 2</span>");
    expect(body).toContain("<b>failed sign-ins</b><span>highest 0</span>");
    expect(status).toBe("good");
    expect(head).toBe("the last 72 hours · last report 25m ago");
  });

  it("breaks a line at an hour without a report", () => {
    const requests = (...hours: number[]) =>
      page(...hours.map((back) =>
        report(A, HOUR - back * HOUR_MS, "everything", "requests")
      )).body.match(/<path d="([^"]*)"/g)![2];
    expect(requests(2, 1, 0).match(/M/g)).toHaveLength(1);
    expect(requests(3, 1, 0).match(/M/g)).toHaveLength(2);
  });

  it("lists what is past a limit and shows its color", () => {
    const { body, status } = page(
      report(A, HOUR, "principal", "requests", { past_ceiling: 2 }),
    );
    expect(status).toBe("bad");
    expect(body).toContain('<span class="dot red"></span>');
    expect(body).toContain(
      `${A}, hour from 2026-12-22 05:00 UTC: 2 of scope principal passed`,
    );
    expect(body).not.toContain("Nothing is near");
  });

  it("says how many damaged lines were left out, if any", () => {
    const good = report(A, HOUR, "everything", "requests");
    expect(page(good).body).not.toContain("damaged");
    expect(page(good, [good[0], good[1], "cut"]).body).toContain(
      "1 damaged lines were left out",
    );
  });

  it("shows a router that has passed a ceiling before its first report", () => {
    const { body } = page(
      report(B, HOUR, "everything", "requests"),
      line(A, NOW, {
        event: "memory-router-usage-ceiling",
        hour: (HOUR + HOUR_MS) / 1000,
        scope: "everything",
        resource: "requests",
      }),
    );
    expect(body).toContain(`${A}<small>no hourly report</small>`);
    expect(body).toContain("all clients together passed a ceiling");
  });

  it("says where the names are, with reports or without", () => {
    for (const content of [routerUsagePage(undefined, NOW), page()]) {
      expect(content.body).toContain("memory-router-usage-ceiling");
      expect(content.status).toBeUndefined();
    }
  });
});
