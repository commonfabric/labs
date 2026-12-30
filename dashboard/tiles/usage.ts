/**
 * Says whether anything is near a usage limit or past one: a client of the
 * Memory routers, from the hourly reports that the routers write
 * (`router-usage.ts`), or a service that calls AI models, from what the AI
 * gateway's token counter logs (`ai-usage.ts`). The page behind it,
 * `usage-overview.ts`, says how clients are served and what needs attention.
 * `usage-page.ts` shows where every limit stands and a history of events.
 * `router-usage-page.ts` draws the routers' reports hour by hour.
 *
 * An old report is no fault: a router writes an hour's report when the next
 * use arrives. So the tile says how old the last one is, and is gray only when
 * a deployment has none in the hours it reads.
 */

import {
  aiToday,
  aiUsageTable,
  EVERYTHING,
  fetchAiUsage,
} from "../ai-usage.ts";
import { ROUTER_USAGE_HOURS } from "../config.ts";
import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { compactSpan, sparkline } from "../lib.ts";
import { livePageResponse } from "../live-page.ts";
import {
  fetchUsage,
  type FindingKind,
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
import { USAGE_PATH, usagePage } from "../usage-overview.ts";
import { turnsManyAway } from "../usage-problems.ts";
import {
  USAGE_DETAILS_PATH,
  usageDetailsPage,
  type UsageRead,
  usageStatus,
} from "../usage-page.ts";

const BYTES_COLOR = "#6ea8fe";

const HEADLINES: Record<FindingKind, string> = {
  past: "past a limit",
  near: "near a limit",
  fault: "needs a look",
  silent: "report missing",
};

/** How much of the ceiling on all AI services together is used today. */
function aiShare({ ai, aiFailure }: UsageRead, now: number): string {
  if (!ai || aiFailure) return "";
  const all = aiToday(ai, now).totals
    .find(({ service }) => service === EVERYTHING);
  if (!all?.ceiling) return "";
  return ` · AI ${Math.floor(100 * all.tokens / all.ceiling)}%`;
}

/** The view of what was `read`, as it stands at `now`. */
export function usageView(read: UsageRead, now: number): TileView {
  const link = { href: USAGE_PATH, hint: "problems, limits, AI use and history" };
  const usage = read.routers ?? { deployments: [], damaged: [], silent: [] };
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
  const { status, worst } = usageStatus(read, now);
  const fault = !read.routersFailure && turnsManyAway(read, now);
  const unread = read.routersFailure
    ? "routers cannot be read"
    : read.aiFailure
    ? "AI counter cannot be read"
    : undefined;
  if (fault && status !== "bad") {
    return {
      status: "bad",
      value: "requests refused",
      sub: (unread ?? age) + aiShare(read, now),
      extra,
      ...link,
    };
  }
  if (worst && (last || worst.kind !== "silent")) {
    return {
      status,
      value: HEADLINES[worst.kind],
      sub: worst.kind === "silent"
        ? `${usage.silent.length} without one in ${ROUTER_USAGE_HOURS} hours`
        : (unread ?? age) + aiShare(read, now),
      extra,
      ...link,
    };
  }
  if (!last) return { status: "unknown", value: "—", sub: age, ...link };
  const bytes = humanBytes(last.bytesToClients + last.bytesFromClients);
  return {
    status: "good",
    value: `${last.clients} client${last.clients === 1 ? "" : "s"}`,
    sub: `${bytes} an hour · ${age}${aiShare(read, now)}`,
    extra,
    ...link,
  };
}

/** The tile, and the pages that show what it last read. */
export function createUsage(clock: () => number = Date.now): Tile {
  const read: UsageRead = {};
  const failed = (before: ReadFailure | undefined, error: unknown) => ({
    since: before?.since ?? clock(),
    reason: describeFailure(error),
  });
  return {
    label: "usage",
    intervalMs: 5 * 60_000,
    async collect(ctx): Promise<TileView> {
      const tables = ctx.env("ROUTER_USAGE_TABLES");
      if (!tables) {
        return {
          status: "unknown",
          value: "—",
          sub: "set ROUTER_USAGE_TABLES",
        };
      }
      const readAi = async () => {
        const table = aiUsageTable(ctx.env("AI_USAGE_TABLE"));
        return table ? await fetchAiUsage(table, ctx.env) : undefined;
      };
      // Each is shown as soon as both have answered, also when one has failed.
      const [routers, ai] = await Promise.allSettled([
        (async () => await fetchUsage(usageTables(tables), ctx.env, clock()))(),
        readAi(),
      ]);
      if (routers.status === "fulfilled") {
        read.routers = routers.value;
        read.routersFailure = undefined;
      } else {
        read.routersFailure = failed(read.routersFailure, routers.reason);
      }
      if (ai.status === "fulfilled") {
        read.ai = ai.value;
        read.aiFailure = undefined;
      } else {
        read.aiFailure = failed(read.aiFailure, ai.reason);
      }
      const view = usageView(read, clock());
      const { worst } = usageStatus(read, clock());
      if (view.status !== "bad" && worst?.kind !== "past") {
        if (routers.status === "rejected") throw routers.reason;
        if (ai.status === "rejected") throw ai.reason;
      }
      return view;
    },
    routes: [{
      path: USAGE_PATH,
      live: true,
      handler: () => livePageResponse(usagePage(read, clock())),
    }, {
      path: USAGE_DETAILS_PATH,
      live: true,
      handler: (_request, url) =>
        livePageResponse(usageDetailsPage(read, clock(), url.searchParams)),
    }, {
      path: ROUTER_USAGE_PATH,
      live: true,
      handler: () =>
        livePageResponse(
          routerUsagePage(read.routers, clock(), read.routersFailure),
        ),
    }],
  };
}

export const usage: Tile = createUsage();
