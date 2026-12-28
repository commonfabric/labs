/**
 * Says whether anything that uses the Memory routers is near a limit or past
 * one, and whether the reports that say so are complete, from the hourly usage
 * reports the routers write (`router-usage.ts`). The page behind it,
 * `router-usage-page.ts`, draws the reports of the tile's last collection.
 *
 * An old report is no fault: a router writes an hour's report when the next
 * use arrives. So the tile says how old the last one is, and is gray only when
 * a deployment has none in the hours it reads.
 */

import { ROUTER_USAGE_HOURS } from "../config.ts";
import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { compactSpan, sparkline } from "../lib.ts";
import { livePageResponse } from "../live-page.ts";
import {
  type AllUsage,
  fetchUsage,
  FINDING_STATUS,
  type FindingKind,
  findings,
  humanBytes,
  lastHour,
  lastWritten,
  totals,
  usageTables,
} from "../router-usage.ts";
import {
  type ReadFailure,
  ROUTER_USAGE_PATH,
  routerUsagePage,
} from "../router-usage-page.ts";
import { themedChartSeries } from "../theme.ts";
import type { Tile, TileView } from "../types.ts";

const BYTES_COLOR = "#6ea8fe";

const HEADLINES: Record<FindingKind, string> = {
  past: "past a limit",
  near: "near a limit",
  fault: "needs a look",
  silent: "report missing",
};

/** The view of `usage` as it stands at `now`. */
export function routerUsageView(usage: AllUsage, now: number): TileView {
  const link = { href: ROUTER_USAGE_PATH, hint: "hourly charts" };
  const routers = usage.deployments.flatMap((one) => one.routers);
  const written = lastWritten(usage);
  const last = lastHour(routers, now);
  const age = written === undefined
    ? `no report in ${ROUTER_USAGE_HOURS} hours`
    : `report ${compactSpan(now - written)} ago`;
  const extra = last && sparkline(
    totals(routers).map((hour) => hour.bytesToClients + hour.bytesFromClients),
    themedChartSeries(BYTES_COLOR).color,
    undefined,
    true,
  );
  const [worst] = findings(usage, now);
  if (worst && (last || worst.kind !== "silent")) {
    return {
      status: FINDING_STATUS[worst.kind],
      value: HEADLINES[worst.kind],
      sub: worst.kind === "silent"
        ? `${usage.silent.length} without one in ${ROUTER_USAGE_HOURS} hours`
        : age,
      extra,
      ...link,
    };
  }
  if (!last) return { status: "unknown", value: "—", sub: age, ...link };
  const bytes = humanBytes(last.bytesToClients + last.bytesFromClients);
  return {
    status: "good",
    value: `${last.clients} client${last.clients === 1 ? "" : "s"}`,
    sub: `${bytes} an hour · ${age}`,
    extra,
    ...link,
  };
}

/** The tile, and the page that shows what it last read. */
export function createRouterUsage(clock: () => number = Date.now): Tile {
  let latest: AllUsage | undefined;
  let failure: ReadFailure | undefined;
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
      try {
        latest = await fetchUsage(tables, ctx.env);
        failure = undefined;
      } catch (error) {
        const since = failure?.since ?? clock();
        failure = { since, reason: describeFailure(error) };
        throw error;
      }
      return routerUsageView(latest, clock());
    },
    routes: [{
      path: ROUTER_USAGE_PATH,
      live: true,
      handler: () =>
        livePageResponse(routerUsagePage(latest, clock(), failure)),
    }],
  };
}

export const routerUsage: Tile = createRouterUsage();
