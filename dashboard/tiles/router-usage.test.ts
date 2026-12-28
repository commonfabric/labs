import { expect } from "@std/expect";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  ceilingLine,
  HOUR_MS,
  queryResult,
  report,
} from "../test/router-usage-reports.ts";
import type { Ctx, Tile } from "../types.ts";
import { createRouterUsage } from "./router-usage.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const HOST = "memory-router-x-aaaa";
const TABLES = "p.x_usage.reports,p.y_usage.reports";

const context = (tables?: string): Ctx => ({
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: (key) => key === "ROUTER_USAGE_TABLES" ? tables : undefined,
});

const pageOf = async (tile: Tile) => {
  const url = new URL("http://dashboard/router-usage");
  const response = await tile.routes![0].handler(new Request(url), url);
  return { status: response.status, html: await response.text() };
};

describe("router usage tile", () => {
  const realFetch = globalThis.fetch;
  let queries: { url: string; query: string }[];
  let answers: Record<string, () => Response>;

  beforeEach(() => {
    queries = [];
    answers = {};
    globalThis.fetch = (input, init) => {
      const url = String(input);
      if (!url.startsWith("https://bigquery.googleapis.com/")) {
        return Promise.resolve(Response.json({ access_token: "t" }));
      }
      const { query } = JSON.parse(String(init?.body));
      queries.push({ url, query });
      const table = Object.keys(answers).find((name) => query.includes(name));
      return Promise.resolve(
        table ? answers[table]() : new Response("", { status: 404 }),
      );
    };
  });

  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  it("is gray without tables, and asks for nothing", async () => {
    expect(await createRouterUsage(() => NOW).collect(context())).toEqual({
      status: "unknown",
      value: "—",
      sub: "set ROUTER_USAGE_TABLES",
    });
    expect(queries).toEqual([]);
  });

  it("is gray while no report has come", async () => {
    const tile = createRouterUsage(() => NOW);
    expect(tile.routes![0].live).toBe(true);
    expect((await pageOf(tile)).html).toContain("has not read any usage");
    expect(await tile.collect(context(TABLES))).toMatchObject({
      status: "unknown",
      sub: "no report in 72 hours",
      href: "/router-usage",
    });
    expect((await pageOf(tile)).html).toContain(
      "no report in 72 hours in p.x_usage.reports",
    );
  });

  it("fails when a table cannot be read, and its page says so", async () => {
    let now = NOW;
    const tile = createRouterUsage(() => now);
    answers.x_usage = () =>
      queryResult([report(HOST, HOUR, "space", "requests")]);
    answers.y_usage = answers.x_usage;
    await tile.collect(context(TABLES));
    expect((await pageOf(tile)).html).not.toContain("cannot be read");

    answers.x_usage = () => new Response("", { status: 403 });
    await expect(tile.collect(context(TABLES))).rejects.toThrow("HTTP 403");
    now += 60_000;
    await expect(tile.collect(context(TABLES))).rejects.toThrow("HTTP 403");
    const { html } = await pageOf(tile);
    expect(html).toContain("cannot be read since 2026-12-22 06:26 UTC");
    expect(html).toContain(HOST);

    answers.x_usage = answers.y_usage;
    await tile.collect(context(TABLES));
    expect((await pageOf(tile)).html).not.toContain("cannot be read");
  });

  it("does not take a missing access token for a missing table", async () => {
    globalThis.fetch = () => Promise.resolve(new Response("", { status: 404 }));
    await expect(createRouterUsage(() => NOW).collect(context(TABLES)))
      .rejects.toThrow("metadata token failed");
  });

  it("is gray when one deployment has no report", async () => {
    answers.x_usage = () =>
      queryResult([report(HOST, HOUR, "space", "requests")]);
    const missing = {
      status: "unknown",
      value: "report missing",
      sub: "1 without one in 72 hours",
    };
    for (
      const answer of [
        () => new Response("", { status: 404 }),
        () => queryResult([]),
        () => queryResult([ceilingLine("memory-router-y-b", 0, 0)]),
      ]
    ) {
      answers.y_usage = answer;
      const tile = createRouterUsage(() => NOW);
      expect(await tile.collect(context(TABLES))).toMatchObject(missing);
      expect((await pageOf(tile)).html).toContain("in p.y_usage.reports");
    }
  });

  it("counts the deployments without a report", async () => {
    answers.x_usage = () =>
      queryResult([report(HOST, HOUR, "space", "requests")]);
    const tables = `${TABLES},p.z_usage.reports`;
    expect(await createRouterUsage(() => NOW).collect(context(tables)))
      .toMatchObject({ sub: "2 without one in 72 hours" });
  });

  it("is red for a passed ceiling before the first report", async () => {
    answers.x_usage = () =>
      queryResult([ceilingLine(HOST, HOUR + HOUR_MS, NOW)]);
    expect(await createRouterUsage(() => NOW).collect(context(TABLES)))
      .toMatchObject({
        status: "bad",
        value: "past a limit",
        sub: "no report in 72 hours",
      });
  });

  it("shows the last hour of every table together", async () => {
    answers.x_usage = () =>
      queryResult([
        report(HOST, HOUR - HOUR_MS, "everything", "bytes-to-client"),
        report(HOST, HOUR, "everything", "bytes-to-client", { max: 3e9 }),
        report(HOST, HOUR, "principal", "bytes-to-client", { scopes: 11 }),
      ]);
    answers.y_usage = () =>
      queryResult([
        report("memory-router-y-bbbb", HOUR, "everything", "bytes-to-client", {
          max: 1e8,
        }),
        report("memory-router-y-bbbb", HOUR, "principal", "requests"),
      ]);
    const tile = createRouterUsage(() => NOW);
    const view = await tile.collect(context(TABLES));
    expect(view).toMatchObject({
      status: "good",
      value: "12 clients",
      sub: "3.1 GB an hour · report 25m ago",
      href: "/router-usage",
    });
    expect(view.extra).toContain("<svg");
    expect(queries.map(({ url }) => url)).toEqual([
      "https://bigquery.googleapis.com/bigquery/v2/projects/p/queries",
      "https://bigquery.googleapis.com/bigquery/v2/projects/p/queries",
    ]);
    expect(queries[0].query).toContain("FROM `p.x_usage.reports`");
    expect(queries[0].query).toContain("INTERVAL 72 HOUR");
    expect(queries[0].query).toContain("TO_JSON_STRING(labels)");
    expect(queries[0].query).toContain(
      "'memory-router-(usage|client-settings)'",
    );
    expect(queries[0].query).toMatch(/ORDER BY timestamp$/);

    const { status, html } = await pageOf(tile);
    expect(status).toBe(200);
    expect(html).toContain("<h2>memory-router-x</h2>");
    expect(html).toContain("<h2>memory-router-y</h2>");
    expect(html).toContain("No limit was passed");
    expect(html).toContain("to clients: 3.0 GB");
  });

  it("draws the bytes of each hour", async () => {
    answers.y_usage = () =>
      queryResult([
        report("memory-router-y-bbbb", HOUR, "principal", "requests"),
      ]);
    const drawn = async (max: number) => {
      answers.x_usage = () =>
        queryResult([
          report(HOST, HOUR - HOUR_MS, "everything", "bytes-to-client"),
          report(HOST, HOUR, "everything", "bytes-to-client", { max }),
        ]);
      const tile = createRouterUsage(() => NOW);
      return (await tile.collect(context(TABLES))).extra;
    };
    expect(await drawn(9)).not.toBe(await drawn(1));
  });

  it("shows an hour that has ended, not the part of the present one", async () => {
    const part = report(HOST, HOUR + HOUR_MS, "principal", "requests");
    answers.x_usage = answers.y_usage = () =>
      queryResult([
        report(HOST, HOUR, "principal", "requests", { scopes: 5 }),
        [String(NOW), part[1], part[2]],
      ]);
    expect(await createRouterUsage(() => NOW).collect(context(TABLES)))
      .toMatchObject({ value: "10 clients" });
  });

  it("is orange near a limit or with faulty reports, and red past one", async () => {
    answers.y_usage = () =>
      queryResult([report("memory-router-y-bbbb", HOUR, "space", "requests")]);
    const view = (numbers: Record<string, unknown>) => {
      answers.x_usage = () =>
        queryResult([report(HOST, HOUR, "principal", "requests", numbers)]);
      return createRouterUsage(() => NOW).collect(context(TABLES));
    };
    expect(await view({ max: 90, ceiling: 100 })).toMatchObject({
      status: "warn",
      value: "near a limit",
      sub: "report 25m ago",
    });
    expect(await view({ max: 101, ceiling: 100, past_ceiling: 1 }))
      .toMatchObject({ status: "bad", value: "past a limit" });
    expect(await view({ max: null })).toMatchObject({
      status: "warn",
      value: "needs a look",
    });
    expect(await view({ uncounted: 1 })).toMatchObject({
      status: "warn",
      value: "needs a look",
    });
    expect(await view({ max: 1 })).toMatchObject({
      status: "good",
      value: "1 client",
    });
  });
});
