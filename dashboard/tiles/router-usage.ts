/**
 * Says whether anything that uses the Memory routers is near a limit or past
 * one, from the hourly usage reports the routers write (`router-usage.ts`).
 * The page behind it, `router-usage-page.ts`, draws the reports of the tile's
 * last collection.
 *
 * An old report is no fault: a router writes an hour's report when the next
 * use arrives. So the tile says how old the last one is, and is gray only when
 * there is none in the hours it reads.
 */

import { ROUTER_USAGE_HOURS } from "../config.ts";
import { compactSpan, sparkline } from "../lib.ts";
import { livePageResponse } from "../live-page.ts";
import {
  fetchUsage,
  findings,
  humanBytes,
  lastWritten,
  type RouterUsage,
  totals,
  usageTables,
} from "../router-usage.ts";
import { ROUTER_USAGE_PATH, routerUsagePage } from "../router-usage-page.ts";
import { themedChartSeries } from "../theme.ts";
import type { Tile, TileView } from "../types.ts";

const BYTES_COLOR = "#6ea8fe";

/** The view of `usage` as it stands at `now`. */
export function routerUsageView(usage: RouterUsage, now: number): TileView {
  const link = { href: ROUTER_USAGE_PATH, hint: "hourly charts" };
  const written = lastWritten(usage);
  if (written === undefined) {
    return {
      status: "unknown",
      value: "—",
      sub: `no report in ${ROUTER_USAGE_HOURS} hours`,
      ...link,
    };
  }
  const found = findings(usage, now);
  const past = found.filter(({ status }) => status === "bad").length;
  const age = `report ${compactSpan(now - written)} ago`;
  const hours = totals(usage.deployments.flatMap(({ routers }) => routers));
  const last = hours.at(-1)!;
  const { color } = themedChartSeries(BYTES_COLOR);
  const extra = sparkline(
    hours.map((hour) => hour.bytesToClients + hour.bytesFromClients),
    color,
    undefined,
    true,
  );
  if (past > 0) {
    return { status: "bad", value: "past a limit", sub: age, extra, ...link };
  }
  if (found.length > 0) {
    return { status: "warn", value: "near a limit", sub: age, extra, ...link };
  }
  return {
    status: "good",
    value: `${last.clients} client${last.clients === 1 ? "" : "s"}`,
    sub: `${humanBytes(last.bytesToClients + last.bytesFromClients)} an hour · ${age}`,
    extra,
    ...link,
  };
}

/** The tile, and the page that shows what it last read. */
export function createRouterUsage(clock: () => number = Date.now): Tile {
  let latest: RouterUsage | undefined;
  return {
    label: "router usage",
    intervalMs: 5 * 60_000,
    async collect(ctx): Promise<TileView> {
      const tables = usageTables(ctx.env("ROUTER_USAGE_TABLES"));
      if (tables.length === 0) {
        return {
          status: "unknown",
          value: "—",
          sub: "set ROUTER_USAGE_TABLES",
        };
      }
      latest = await fetchUsage(tables, ctx.env);
      return routerUsageView(latest, clock());
    },
    routes: [{
      path: ROUTER_USAGE_PATH,
      live: true,
      handler: () => livePageResponse(routerUsagePage(latest, clock())),
    }],
  };
}

export const routerUsage: Tile = createRouterUsage();
