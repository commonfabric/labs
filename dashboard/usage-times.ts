/**
 * How long clients waited for the answers to their reads and saves, from the
 * lines that the routers write of each ten minutes. Percentiles cannot be added
 * up, so each comes from the counts of every range of time, as the router makes
 * its own (`src/histogram.rs` in the infra repository's `memory-router`).
 */

import { maxOf } from "@commonfabric/collections/math";

import { RANGES, TEN_MINUTES_MS } from "./router-minutes.ts";
import { HOUR_MS, type Router } from "./router-usage.ts";

export const REQUESTS = ["save", "read"] as const;
export type Request = typeof REQUESTS[number];

/** Everybody, or all but the one or two busiest clients of a router. */
export type Who = "all" | "others";

/** Where range `index` ends, in milliseconds. The last one has no end. */
function endOf(index: number): number {
  if (index === 0) return 1;
  if (index === RANGES - 1) return Infinity;
  const at = index - 1;
  return (5 + at % 4) * 2 ** Math.floor(at / 4) / 4;
}

/**
 * The time in milliseconds that `percent` of the answers in `counts` did not
 * exceed: the end of its range, or the longest time if that is less.
 */
export function percentile(
  counts: readonly number[],
  percent: number,
  longest: number,
): number {
  const total = counts.reduce((sum, count) => sum + count, 0);
  const rank = Math.ceil(total * percent / 100);
  let seen = 0;
  const index = counts.findIndex((count) => {
    seen += count;
    return count > 0 && seen >= rank;
  });
  return Math.min(endOf(index), longest);
}

/** How one kind of request went for some clients over a time. */
export interface Waits {
  answered: number;

  /** How many of the answers the percentiles are made from. */
  timed: number;
  p50: number;
  p95: number;
  p99: number;
  longest: number;

  /** The requests that the client left after it had waited five seconds. */
  unanswered: number;

  /**
   * The ten minutes of one router in which the most clients waited long. Clients
   * of several tens of minutes can be the same, so they do not add up.
   */
  waited: { clients: number; of: number; overMs: number };
}

/** When the newest ten minutes began that a router timed, if any did. */
export function newestTimes(routers: readonly Router[]): number | undefined {
  const all = routers.flatMap(({ minutes }) => minutes.times);
  return all.length === 0 ? undefined : maxOf(all.map(({ from }) => from));
}

/** The requests of one kind from `start` until `end`, or undefined for none. */
export function waitsIn(
  routers: readonly Router[],
  request: Request,
  who: Who,
  start: number,
  end = Infinity,
): Waits | undefined {
  const mine = (line: { from: number; request: string; who: string }) =>
    line.request === request && line.who === who && line.from >= start &&
    line.from < end;
  const lines = routers.flatMap(({ minutes }) => minutes.times.filter(mine));
  if (lines.length === 0) return undefined;
  const counts = Array<number>(RANGES).fill(0);
  for (const { minutes } of routers) {
    for (const line of minutes.ranges.filter(mine)) {
      line.counts.forEach((count, index) => counts[index] += count);
    }
  }
  const longest = maxOf(lines.map(({ maxMs }) => maxMs ?? 0));
  const [most] = lines.toSorted((a, b) =>
    b.waited - a.waited || a.clients - b.clients
  );
  return {
    answered: lines.reduce((sum, { answered }) => sum + answered, 0),
    timed: counts.reduce((sum, count) => sum + count, 0),
    p50: percentile(counts, 50, longest),
    p95: percentile(counts, 95, longest),
    p99: percentile(counts, 99, longest),
    longest,
    unanswered: lines.reduce((sum, { unanswered }) => sum + unanswered, 0),
    waited: {
      clients: most.waited,
      of: most.clients,
      overMs: most.waitedOverMs,
    },
  };
}

/** The last hour of ten minutes that the routers timed: from and until when. */
export function lastTimes(
  routers: readonly Router[],
): { start: number; end: number } | undefined {
  const newest = newestTimes(routers);
  return newest === undefined ? undefined : {
    start: newest + TEN_MINUTES_MS - HOUR_MS,
    end: newest + TEN_MINUTES_MS,
  };
}

/**
 * The largest part that one client had in ten minutes of the time from `start`:
 * of one router's requests, and of its bytes.
 */
export function busiestIn(
  routers: readonly Router[],
  start: number,
): { requests: number; bytes: number } {
  const lines = routers.flatMap(({ minutes }) =>
    minutes.times.filter(({ from }) => from >= start)
  );
  return {
    requests: maxOf([0, ...lines.map((line) => line.topRequestsPercent)]),
    bytes: maxOf([0, ...lines.map((line) => line.topBytesPercent)]),
  };
}

/** `ms` as people say it, such as "under 1 ms", "320 ms" or "1.5 s". */
export const waitText = (ms: number): string =>
  ms <= 1
    ? "under 1 ms"
    : ms < 1000
    ? `${Math.round(ms)} ms`
    : `${Number((ms / 1000).toFixed(ms < 10_000 ? 1 : 0))} s`;
