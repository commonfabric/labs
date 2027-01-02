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
import { finalLines, reachedLine, soFarLine } from "../test/ai-usage-lines.ts";
import { faviconHref } from "../favicon.ts";
import type { Ctx, Tile } from "../types.ts";
import { createUsage } from "./usage.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const HOST = "memory-router-x-aaaa";
const TABLES = "p.x_usage.reports,p.y_usage.reports";

const DAY_ENDS = Date.parse("2026-12-23T00:00:00Z");

const context = (tables?: string, ai?: string): Ctx => ({
  runs: () => Promise.resolve([]),
  runsFor: () => Promise.resolve([]),
  env: (key) =>
    ({ ROUTER_USAGE_TABLES: tables, AI_USAGE_TABLE: ai } as Record<
      string,
      string | undefined
    >)[key],
});

const pageOf = async (tile: Tile, address = "/router-usage") => {
  const url = new URL(address, "http://dashboard");
  const route = tile.routes!.find(({ path }) => path === url.pathname)!;
  const response = await route.handler(new Request(url), url);
  return { status: response.status, html: await response.text() };
};

/** The status that a page shows as its icon. A gray page has an empty one. */
const shown = (html: string) =>
  (["bad", "warn", "good"] as const)
    .find((status) => html.includes(faviconHref(status))) ?? "unknown";

describe("usage tile", () => {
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
    expect(await createUsage(() => NOW).collect(context())).toEqual({
      status: "unknown",
      value: "—",
      sub: "set ROUTER_USAGE_TABLES",
    });
    expect(queries).toEqual([]);
  });

  it("is gray while no report has come", async () => {
    const tile = createUsage(() => NOW);
    expect(tile.routes!.map(({ live }) => live)).toEqual([
      true,
      true,
      true,
    ]);
    expect((await pageOf(tile)).html).toContain("has not read any usage");
    expect(await tile.collect(context(TABLES))).toMatchObject({
      status: "unknown",
      sub: "no report in 72 hours",
      href: "/usage",
    });
    expect((await pageOf(tile)).html).toContain(
      "no report in 72 hours in p.x_usage.reports",
    );
  });

  it("fails when a table cannot be read, and its page says so", async () => {
    let now = NOW;
    const tile = createUsage(() => now);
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
    await expect(createUsage(() => NOW).collect(context(TABLES)))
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
        () =>
          queryResult([
            report("memory-router-y-b", HOUR - 80 * HOUR_MS, "space", "requests"),
          ]),
      ]
    ) {
      answers.y_usage = answer;
      const tile = createUsage(() => NOW);
      expect(await tile.collect(context(TABLES))).toMatchObject(missing);
      expect((await pageOf(tile)).html).toContain("in p.y_usage.reports");
    }
  });

  it("counts the deployments without a report", async () => {
    answers.x_usage = () =>
      queryResult([report(HOST, HOUR, "space", "requests")]);
    const tables = `${TABLES},p.z_usage.reports`;
    expect(await createUsage(() => NOW).collect(context(tables)))
      .toMatchObject({ sub: "2 without one in 72 hours" });
  });

  it("is orange for a passed ceiling before the first report", async () => {
    answers.x_usage = () =>
      queryResult([ceilingLine(HOST, HOUR + HOUR_MS, NOW)]);
    expect(await createUsage(() => NOW).collect(context(TABLES)))
      .toMatchObject({
        status: "warn",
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
    const tile = createUsage(() => NOW);
    const view = await tile.collect(context(TABLES));
    expect(view).toMatchObject({
      status: "good",
      value: "12 clients",
      sub: "3.1 GB an hour · report 25m ago",
      href: "/usage",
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
      "'memory-router-(usage-(hour|ceiling|refusals|times|time-ranges)|client-settings)'",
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
      const tile = createUsage(() => NOW);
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
    expect(await createUsage(() => NOW).collect(context(TABLES)))
      .toMatchObject({ value: "10 clients" });
  });

  it("is red when a fault of ours turned many clients away", async () => {
    answers.y_usage = () =>
      queryResult([report("memory-router-y-bbbb", HOUR, "space", "requests")]);
    const view = (resource: string, scopes: number) => {
      answers.x_usage = () =>
        queryResult([
          report(HOST, HOUR - HOUR_MS, "principal", resource, { scopes }),
          report(HOST, HOUR, "principal", resource, { scopes }),
        ]);
      return createUsage(() => NOW).collect(context(TABLES));
    };
    expect(await view("streams-refused-by-host", 3)).toMatchObject({
      status: "bad",
      value: "requests refused",
      sub: "report 25m ago",
    });
    expect(await view("streams-refused-by-host", 2))
      .toMatchObject({ status: "warn", value: "requests refused" });
  });

  it("says that an old report can mean that nobody used the routers", async () => {
    answers.x_usage = answers.y_usage = () =>
      queryResult([report(HOST, HOUR, "principal", "requests")]);
    const at = (now: number) => createUsage(() => now).collect(context(TABLES));
    expect(await at(NOW + 3 * HOUR_MS)).toMatchObject({
      status: "unknown",
      value: "no report",
      sub: "since 06:01 UTC: no use, or no reporting",
    });
    expect(await at(NOW)).toMatchObject({ status: "good" });
  });

  it("has the same status as both its pages", async () => {
    answers.y_usage = () =>
      queryResult([report("memory-router-y-bbbb", HOUR, "space", "requests")]);
    const seen = new Set<string>();
    for (
      const [scope, resource, scopes, others] of [
        ["principal", "refusals", 30, 30],
        ["principal", "refusals", 2, 30],
        ["principal", "streams-refused-by-host", 9, 30],
        ["principal", "connections-past-limit", 1, 30],
        ["address", "sign-ins-failed", 40, 0],
        ["address", "sign-ins-failed", 40, 30],
        ["address", "sign-ins-failed", 1, 30],
      ] as const
    ) {
      for (const now of [NOW, NOW + 3 * HOUR_MS]) {
        answers.x_usage = () =>
          queryResult([
            report(HOST, HOUR, scope, resource, { scopes }),
            ...(others > 0
              ? [report(HOST, HOUR, "principal", "requests", { scopes: others })]
              : []),
          ]);
        const tile = createUsage(() => now);
        const { status } = await tile.collect(context(TABLES));
        for (const path of ["/usage", "/usage-details"]) {
          expect(shown((await pageOf(tile, path)).html)).toBe(status);
        }
        seen.add(status);
      }
    }
    expect([...seen].sort()).toEqual(["bad", "good", "unknown", "warn"]);
  });

  it("is orange near a limit, past one, and with faulty reports", async () => {
    answers.y_usage = () =>
      queryResult([report("memory-router-y-bbbb", HOUR, "space", "requests")]);
    const view = (numbers: Record<string, unknown>) => {
      answers.x_usage = () =>
        queryResult([report(HOST, HOUR, "principal", "requests", numbers)]);
      return createUsage(() => NOW).collect(context(TABLES));
    };
    expect(await view({ max: 90, ceiling: 100 })).toMatchObject({
      status: "warn",
      value: "near a limit",
      sub: "report 25m ago",
    });
    expect(await view({ max: 101, ceiling: 100, past_ceiling: 1 }))
      .toMatchObject({ status: "warn", value: "past a limit" });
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

  describe("with the AI counter's lines", () => {
    const AI = "p.ai_usage.stdout";
    const soFar = (tokens: number) =>
      soFarLine(NOW - 60_000, 0, DAY_ENDS, "(everything)", tokens, 1000);

    beforeEach(() => {
      answers.x_usage = answers.y_usage = () =>
        queryResult([report(HOST, HOUR, "principal", "requests")]);
    });

    it("says how much of the ceiling on all services is used", async () => {
      answers.ai_usage = () => queryResult([soFar(120)]);
      const tile = createUsage(() => NOW);
      expect(await tile.collect(context(TABLES, AI))).toMatchObject({
        status: "good",
        sub: "0 B an hour · report 25m ago · AI 12%",
      });
      expect((await pageOf(tile, "/usage-details")).html).toContain("120 of 1,000");
      const { html } = await pageOf(tile, "/usage");
      expect(html).toContain("No client had requests refused");
      expect(html).toContain('href="/usage-details#ai"');
    });

    it("is red past an AI ceiling only when that refuses calls", async () => {
      answers.ai_usage = () => queryResult([soFar(800)]);
      const view = () => createUsage(() => NOW).collect(context(TABLES, AI));
      expect(await view()).toMatchObject({
        status: "warn",
        value: "near a limit",
      });
      answers.ai_usage = () =>
        queryResult([reachedLine(NOW - 60_000, 0, "loom", 7, 5)]);
      expect(await view()).toMatchObject({
        status: "warn",
        value: "past a limit",
      });
      answers.ai_usage = () =>
        queryResult([reachedLine(NOW - 60_000, 0, "loom", 7, 5, true)]);
      expect(await view()).toMatchObject({
        status: "bad",
        value: "past a limit",
      });
    });

    it("works before Cloud Logging has made the table", async () => {
      const tile = createUsage(() => NOW);
      expect(await tile.collect(context(TABLES, AI))).toMatchObject({
        status: "good",
      });
      expect((await pageOf(tile, "/usage-details")).html).toContain(
        "Today's number is not reported yet.",
      );
    });

    it("shows the routers when the AI lines cannot be read, and the reverse", async () => {
      const tile = createUsage(() => NOW);
      answers.ai_usage = () => queryResult([soFar(120)]);
      await tile.collect(context(TABLES, AI));
      answers.ai_usage = () => new Response("", { status: 403 });
      await expect(tile.collect(context(TABLES, AI))).rejects.toThrow("403");
      const first = await pageOf(tile, "/usage-details");
      expect(first.html).toContain("The AI counter's lines cannot be read since");
      expect(first.html).toContain("120 of 1,000");
      expect((await pageOf(tile)).html).not.toContain("cannot be read");

      answers.ai_usage = () => queryResult([soFar(130)]);
      answers.x_usage = () => new Response("", { status: 403 });
      await expect(tile.collect(context(TABLES, AI))).rejects.toThrow("403");
      const { html } = await pageOf(tile, "/usage-details");
      expect(html).toContain("The routers' reports cannot be read since");
      expect(html).toContain("130 of 1,000");
    });

    it("refuses a name that is no table, and still reads the other source", async () => {
      const tile = createUsage(() => NOW);
      await expect(tile.collect(context(TABLES, "x; DROP")))
        .rejects.toThrow("AI_USAGE_TABLE");
      expect(queries.map(({ query }) => query).join()).not.toContain("DROP");
      const { html } = await pageOf(tile, "/usage-details");
      expect(html).toContain("The AI counter's lines cannot be read");
      expect(html).toContain("name no hourly limit");

      answers.ai_usage = () => queryResult([soFar(120)]);
      const other = createUsage(() => NOW);
      await expect(other.collect(context("x; DROP", AI)))
        .rejects.toThrow("ROUTER_USAGE_TABLES");
      expect((await pageOf(other, "/usage-details")).html).toContain("120 of 1,000");
    });

    it("tells of a passed limit also while the other source fails", async () => {
      const fail = () => new Response("", { status: 403 });
      const view = () => createUsage(() => NOW).collect(context(TABLES, AI));
      answers.ai_usage = () =>
        queryResult([reachedLine(NOW - 60_000, 0, "loom", 7, 5)]);
      const reports = answers.x_usage;
      answers.x_usage = fail;
      expect(await view()).toMatchObject({
        status: "warn",
        value: "past a limit",
        sub: "routers cannot be read",
      });
      answers.x_usage = reports;
      answers.y_usage = () =>
        queryResult([
          report(HOST, HOUR, "principal", "requests", { past_ceiling: 1 }),
        ]);
      answers.ai_usage = fail;
      expect(await view()).toMatchObject({
        status: "warn",
        sub: "AI counter cannot be read",
      });
    });

    it("reads 90 days for the history, and 72 hours for the charts", async () => {
      const old = report(HOST, HOUR - 80 * HOUR_MS, "principal", "requests", {
        past_ceiling: 4,
      });
      const recent = report(HOST, HOUR, "principal", "requests");
      answers.x_usage = () => queryResult([old, recent]);
      answers.ai_usage = () =>
        queryResult(finalLines(DAY_ENDS - 86_400_000, 0, DAY_ENDS - 86_400_000, {
          loom: 7,
        }));
      const tile = createUsage(() => NOW);
      await tile.collect(context(TABLES, AI));
      expect((await pageOf(tile, "/usage-details")).html).toContain("4 clients passed");
      expect((await pageOf(tile)).html).not.toContain("4 clients passed");
    });
  });
});
