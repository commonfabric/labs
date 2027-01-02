/**
 * Reads the lines that a Memory router writes of each ten minutes in which
 * somebody used it: for which reasons requests were refused and what became of
 * them, and how long reads and saves took. No line names a client, an address
 * or a space. The infra repository's `memory-router/README.md` defines the
 * fields, under "Refusals" and "Response times".
 *
 * A router that has the lines writes them with the first use after the ten
 * minutes. One that is older writes none, which does not say that nothing was
 * refused.
 */

import { USAGE_MANY_CLIENTS } from "./config.ts";

export const TEN_MINUTES_MS = 600_000;

/** How far a router's clock may be ahead of the time a line was written. */
export const CLOCK_MS = 60_000;

/** What can become of a request that was refused. Each has one of these ends. */
export const ENDS = [
  "came_through",
  "refused_for_good",
  "end_unknown",
  "not_followed",
] as const;
export type End = typeof ENDS[number];

const OUTCOMES = ["refused", "would-refuse", "not-found", "client-left"];
const SCOPES = ["principal", "address"];

/** How one reason met the clients of a router in ten minutes. */
export interface RefusalLine {
  /** When the ten minutes began, and when the line was written. */
  from: number;
  written: number;

  /** The word that the router's journal has for it. */
  reason: string;

  /** Who has to act: `limit`, `ours` or `unknown`. */
  group: string;

  /**
   * `refused`, `would-refuse`, `not-found` or `client-left`. One that
   * `unanswered()` makes has `unanswered`.
   */
  outcome: string;

  /** What `clients` counts: `principal` or `address`. */
  scope: string;
  clients: number;

  /** The requests that met it for the first time. */
  requests: number;

  /** The refusals. A request that is refused again counts again. */
  times: number;

  /** The requests that came to each end in these ten minutes. */
  ends: Record<End, number>;

  /** The longest that a request took that came through. */
  longestMs?: number;
}

/** How one kind of request went in ten minutes. */
export interface TimesLine {
  from: number;
  written: number;

  /** `read` or `save`. */
  request: string;

  /**
   * `all`, or `others`: all but the client that asked the most and the one that
   * carried the most bytes.
   */
  who: string;
  clients: number;

  /** How many of them waited longer than `waitedOverMs` for an answer. */
  waited: number;
  waitedOverMs: number;
  answered: number;

  /** The requests that had waited five seconds or more when the client left. */
  unanswered: number;
  maxMs?: number;

  /** The largest part of all requests, and of all bytes, of one client. */
  topRequestsPercent: number;
  topBytesPercent: number;
}

/** How many ranges of time a router counts answers in. */
export const RANGES = 66;

/** How many answers of one `TimesLine` fell in each range of time. */
export interface RangesLine {
  from: number;
  request: string;
  who: string;
  counts: number[];
}

/** One router's lines on tens of minutes, oldest first. */
export interface Minutes {
  refusals: RefusalLine[];
  times: TimesLine[];
  ranges: RangesLine[];
}

export const noMinutes = (): Minutes => ({
  refusals: [],
  times: [],
  ranges: [],
});

export type Fields = Record<string, unknown>;

export function numberIn(event: Fields, field: string): number {
  const value = event[field];
  if (
    typeof value !== "number" || !(value >= 0) ||
    value > Number.MAX_SAFE_INTEGER
  ) {
    throw new Error(`a report without ${field}`);
  }
  return value;
}

export function textIn(event: Fields, field: string): string {
  const value = event[field];
  if (typeof value !== "string") throw new Error(`a report without ${field}`);
  return value;
}

/** When the ten minutes of a line began. */
function fromIn(event: Fields, written: number): number {
  const from = numberIn(event, "from") * 1000;
  if (from > written + CLOCK_MS) throw new Error("ten minutes to come");
  return from;
}

/** A word that the page must know, because it says what the line counts. */
function wordIn(event: Fields, field: string, words: readonly string[]): string {
  const word = textIn(event, field);
  if (!words.includes(word)) throw new Error(`a ${field} that is not known`);
  return word;
}

/** A group that is not known here does not tell who has to act. */
function groupIn(event: Fields): string {
  const group = textIn(event, "group");
  return group === "limit" || group === "ours" ? group : "unknown";
}

/** The word for a reason. It becomes part of a command that the page shows. */
function reasonIn(event: Fields): string {
  const reason = textIn(event, "reason");
  if (!/^[a-z0-9-]+$/.test(reason)) throw new Error("a reason that is no word");
  return reason;
}

/** A number that is null when there was nothing to measure. */
const measuredIn = (event: Fields, field: string): number | undefined =>
  event[field] === null ? undefined : numberIn(event, field);

/** The counts of every range, from those between the first and the last used. */
function countsIn(event: Fields): number[] {
  const first = numberIn(event, "first_bucket");
  const { buckets } = event;
  if (
    !Number.isInteger(first) || !Array.isArray(buckets) ||
    first + buckets.length > RANGES
  ) throw new Error("ranges of time that do not exist");
  const counts = Array<number>(RANGES).fill(0);
  buckets.forEach((_, index) => {
    counts[first + index] = numberIn({ count: buckets[index] }, "count");
  });
  return counts;
}

/**
 * Adds `event` to `minutes` if it is one of these lines, and says whether it is.
 * Throws on a line that lacks a field.
 */
export function readMinutes(
  minutes: Minutes,
  event: Fields,
  written: number,
): boolean {
  const from = () => fromIn(event, written);
  switch (event.event) {
    case "memory-router-usage-refusals":
      minutes.refusals.push({
        from: from(),
        written,
        reason: reasonIn(event),
        group: groupIn(event),
        outcome: wordIn(event, "outcome", OUTCOMES),
        scope: wordIn(event, "scope", SCOPES),
        clients: numberIn(event, "clients"),
        requests: numberIn(event, "requests"),
        times: numberIn(event, "times"),
        ends: {
          came_through: numberIn(event, "came_through"),
          refused_for_good: numberIn(event, "refused_for_good"),
          end_unknown: numberIn(event, "end_unknown"),
          not_followed: numberIn(event, "not_followed"),
        },
        longestMs: measuredIn(event, "longest_ms"),
      });
      return true;
    case "memory-router-usage-times":
      minutes.times.push({
        from: from(),
        written,
        request: textIn(event, "request"),
        who: textIn(event, "who"),
        clients: numberIn(event, "clients"),
        waited: numberIn(event, "waited"),
        waitedOverMs: numberIn(event, "waited_over_ms"),
        answered: numberIn(event, "answered"),
        unanswered: numberIn(event, "unanswered"),
        maxMs: measuredIn(event, "max_ms"),
        topRequestsPercent: numberIn(event, "top_requests_percent"),
        topBytesPercent: numberIn(event, "top_bytes_percent"),
      });
      return true;
    case "memory-router-usage-time-ranges":
      minutes.ranges.push({
        from: from(),
        request: textIn(event, "request"),
        who: textIn(event, "who"),
        counts: countsIn(event),
      });
      return true;
    default:
      return false;
  }
}

/**
 * The ten minutes of `times` in which many clients waited long for one kind of
 * request and left more requests than had an answer, as lines on a reason. The
 * router has no line on it, because it refused nothing.
 */
export const unanswered = (times: readonly TimesLine[]): RefusalLine[] =>
  times.filter(({ who, answered, unanswered, waited }) =>
    who === "all" && waited >= USAGE_MANY_CLIENTS && unanswered > answered
  ).map(({ from, written, waited, unanswered }) => ({
    from,
    written,
    reason: "no-answer",
    group: "ours",
    outcome: "unanswered",
    scope: "principal",
    clients: waited,
    requests: unanswered,
    times: unanswered,
    ends: {
      came_through: 0,
      refused_for_good: 0,
      end_unknown: unanswered,
      not_followed: 0,
    },
  }));

/** Whether a router with these lines counts refusals by their reason. */
export const saysReasons = ({ refusals, times }: Minutes): boolean =>
  refusals.length + times.length > 0;
