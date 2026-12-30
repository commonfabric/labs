import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { routerUsagePage } from "../router-usage-page.ts";
import { readUsage } from "../router-usage.ts";
import {
  ceilingLine,
  HOUR_MS,
  report,
  settingsLine,
} from "./router-usage-reports.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";

const page = (...rows: string[][]) =>
  routerUsagePage({ ...readUsage(rows), silent: [] }, NOW);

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
      page(
        ...hours.map((back) =>
          report(A, HOUR - back * HOUR_MS, "everything", "requests")
        ),
      ).body.match(/<path d="([^"]*)"/g)![2];
    expect(requests(2, 1, 0).match(/M/g)).toHaveLength(1);
    expect(requests(3, 1, 0).match(/M/g)).toHaveLength(2);
  });

  it("lists what is past a limit and shows its color", () => {
    const { body, status } = page(
      report(A, HOUR, "principal", "requests", { past_ceiling: 2 }),
    );
    expect(status).toBe("warn");
    expect(body).toContain('<span class="dot amber"></span>');
    expect(body).toContain(
      `${A}, hour from 2026-12-22 05:00 UTC: 2 clients passed`,
    );
    expect(body).not.toContain("No limit was passed");
  });

  it("says how many damaged lines were left out, if any", () => {
    const good = report(A, HOUR, "everything", "requests");
    expect(page(good).body).not.toContain("amaged");
    expect(page(good, [good[0], good[1], "cut"]).body).toContain(
      "Damaged lines that were left out: 1.",
    );
  });

  it("shows a router that has passed a ceiling before its first report", () => {
    const { body } = page(
      report(B, HOUR, "everything", "requests"),
      ceilingLine(A, HOUR + HOUR_MS, NOW),
    );
    expect(body).toContain(`${A}<small>no hourly report</small>`);
    expect(body).toContain("all clients together passed the limit on");
  });

  it("says where the names are, with reports or without", () => {
    for (const content of [routerUsagePage(undefined, NOW), page()]) {
      expect(content.body).toContain("memory-router-usage-ceiling");
      expect(content.body).toContain("<ul");
    }
  });

  it("says that nearness is not known until a report gives a ceiling", () => {
    const of = (numbers: Record<string, unknown>) =>
      page(report(A, HOUR, "space", "requests", numbers)).body;
    expect(of({})).toContain("No report of these routers gives an hourly limit");
    expect(of({ ceiling: null })).toContain(
      "No report of these routers gives an hourly limit",
    );
    expect(of({ ceiling: 9 })).not.toContain(
      "No report of these routers gives an hourly limit",
    );
    const both = page(
      report("memory-router-y-cccc", HOUR, "space", "requests"),
      report(A, HOUR, "space", "requests", { ceiling: 9 }),
    ).body;
    expect(both.match(/No report of these routers/g)).toHaveLength(1);
  });

  it("is gray and says why while the reports cannot be read", () => {
    const failure = { since: NOW, reason: "HTTP 403 <b>" };
    const read = {
      ...readUsage([report(A, HOUR, "space", "requests")]),
      silent: [],
    };
    for (const usage of [undefined, read]) {
      const { body, status } = routerUsagePage(usage, NOW, failure);
      expect(status).toBe("unknown");
      expect(body).toContain("cannot be read since 2026-12-22 06:26 UTC");
      expect(body).toContain("HTTP 403 &lt;b&gt;");
      expect(body).not.toContain("No limit was passed");
    }
  });

  it("shows markup in a report as text", () => {
    const { body } = page(
      report(A, HOUR, "space", "requests", { settings: "<i>" }),
    );
    expect(body.match(/&lt;i&gt;/g)).toHaveLength(2);
    expect(body).not.toContain("<i>");
  });

  it("shows what a router without a report says of its settings file", () => {
    const { body, status } = page(settingsLine(A, "refused", NOW));
    expect(status).toBe("warn");
    expect(body).toContain(`${A}: the settings file is refused</li>`);
    expect(body).toContain("no hourly report, settings refused</small>");
  });

  it("names a table without a report, and is gray", () => {
    const usage = {
      ...readUsage([report(A, HOUR, "space", "requests")]),
      silent: ["p.d.t"],
    };
    const { body, status } = routerUsagePage(usage, NOW);
    expect(status).toBe("unknown");
    expect(body).toContain("in p.d.t</li>");
  });

  it("says when less than an hour was counted", () => {
    const of = (covered_secs: number) =>
      page(report(A, HOUR, "space", "requests", { covered_secs })).body;
    expect(of(300)).toContain("05:00 UTC, 5 minutes counted");
    expect(of(3600)).not.toContain("minutes counted");
  });

  it("leaves an hour before the chart out of its scale", () => {
    const old = report(A, HOUR - 72 * HOUR_MS, "everything", "requests", {
      max: 999,
    });
    const { body } = page(old, report(A, HOUR, "everything", "requests"));
    expect(body).toContain("<b>requests</b><span>highest 1</span>");
    expect(body).not.toContain('x="-');
  });
});
