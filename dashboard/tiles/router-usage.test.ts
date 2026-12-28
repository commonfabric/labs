import { expect } from "@std/expect";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { HOUR_MS, queryResult, report } from "../test/router-usage-reports.ts";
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
    expect((await pageOf(tile)).html).toContain("has not read any usage");
    expect(await tile.collect(context(TABLES))).toMatchObject({
      status: "unknown",
      sub: "no report in 72 hours",
      href: "/router-usage",
    });
    expect((await pageOf(tile)).html).toContain("No router sent");
  });

  it("fails when a table cannot be read", async () => {
    answers.x_usage = () => new Response("", { status: 403 });
    await expect(createRouterUsage(() => NOW).collect(context(TABLES)))
      .rejects.toThrow("HTTP 403");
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

    const { status, html } = await pageOf(tile);
    expect(status).toBe(200);
    expect(html).toContain("<h2>memory-router-x</h2>");
    expect(html).toContain("<h2>memory-router-y</h2>");
    expect(html).toContain("Nothing is near a limit");
    expect(html).toContain("to clients: 3.0 GB");
  });

  it("is orange near a limit and red past one", async () => {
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
    expect(await view({ max: 1 })).toMatchObject({
      status: "good",
      value: "1 client",
    });
  });
});
