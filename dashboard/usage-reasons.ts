/**
 * The reasons for which the routers refuse requests and connections, and what
 * became of the requests that each of them met.
 *
 * The router's `src/refusals.rs` in the infra repository lists the reasons, and
 * the group of each comes with its line. A reason that is not known here is
 * shown by its own word.
 */

import { maxOf } from "@commonfabric/collections/math";

import { USAGE_MANY_CLIENTS, USAGE_MANY_PART } from "./config.ts";
import {
  type End,
  ENDS,
  type RefusalLine,
  saysReasons,
  TEN_MINUTES_MS,
} from "./router-minutes.ts";
import {
  type Count,
  COUNTS_MS,
  type Router,
  type RouterHour,
  usageKey,
} from "./router-usage.ts";
import type { Status } from "./types.ts";

/** What each reason says, after "refused because". */
const REASONS: Record<string, string> = {
  "directory-unavailable": "the directory of spaces could not be read",
  "topology-changed": "the set of hosts had just changed",
  "not-placed": "the space was not found",
  "space-limit": "one connection opened too many spaces",
  "ownership-changed": "the space was moving",
  "dial-failed": "the router could not connect to the host",
  "link-refused": "the router's connection to the host had ended",
  "link-lost": "the connection to the host broke",
  "link-unknown-host": "the router had no connection to the host yet",
  "link-placement-older": "the space had moved again meanwhile",
  "directory-overtaken-failed": "the space moved, and no new route was found",
  "toolshed-denied": "the host refused the router's ticket",
  "missing-ticket": "the request had no ticket",
  "invalid-request": "the request was not valid",
  "worker-closed": "the client had left",
  "space-unavailable": "the space was down or recovering",
  "relocation-queue-full": "too many requests waited for the space to move",
  "relocation-deadline": "the space took too long to move",
  "requeue-limit": "the space moved too often for one request",
  "placement-went-back": "the directory gave an older place of the space",
  "placement-limit": "one client had too many requests under way",
  "placement-older": "the space had moved",
  "space-moved": "the space moved",
  "host-changed": "the space moved to another host",
  "stream-refused": "the host refused the stream",
  "subscription-stale": "the space moved while it was read",
  "stream-lost": "the stream to the host broke",
  "host-closing": "the host was stopping",
  "host-fault": "the host failed",
  "authority-lost": "the session had lost its rights",
  "subscription-not-live": "the read had already ended",
  "unknown-subject": "the request named nobody who is signed in",
  "session-limit": "one session asked for too much at once",
  "behind-busy": "an earlier save of the space had to wait",
  "space-stuck": "the host took nothing more for the space",
  "host-busy": "the host said that it is busy",
  "host-refused": "the host, or the space's own program, said no",
  "host-not-found": "the host did not find it",
  "stopped": "an operator had blocked the client",
  "key-connection-rate": "one key connected too often",
  "key-connections-open": "one key had too many connections open",
  "person-connections-open": "one person had too many connections open",
  "authentication-rate": "too many sign-ins came from one address",
  "authentication": "the sign-in proved no key",
  "features": "the client and the router do not fit together",
  "update-required": "the client was too old",
  "unavailable": "the router could not check the sign-in",
  "refused": "the sign-in was refused",
  "renew-refused": "the session could not be renewed",
  "route-limit": "the router had as many streams as it may",
  "host-route-limit": "the host had as many streams as it may",
  "session-route-limit": "one session had too many streams",
  "worker-limit": "the router had as many clients as it may",
  "unauthenticated-limit": "too many connections waited for a sign-in",
  "connection-rate": "too many connections came at once",
  "source-limit": "one address had too many connections",
  "source-unauthenticated-limit":
    "one address had too many connections without a sign-in",
  "source-connection-rate": "one address connected too often",
  "worker-start-failed-preparation":
    "the router could not prepare for the client",
  "worker-start-failed-key-agent": "the router's key program took no client",
  "worker-start-failed-link-agent":
    "the router's link to the hosts took no client",
  "worker-start-failed-directory-agent":
    "the router's directory program took no client",
  "worker-start-failed-control-group":
    "the router could not set the client's bounds",
  "worker-start-failed-process":
    "the router could not start the client's process",
};

export const reasonText = (reason: string): string => REASONS[reason] ?? reason;

/**
 * Faults that no planned move of a space causes, and no restart of a router. They
 * need somebody at once, without waiting for a second hour.
 */
const URGENT = new Set([
  "worker-start-failed-preparation",
  "worker-start-failed-key-agent",
  "worker-start-failed-link-agent",
  "worker-start-failed-directory-agent",
  "worker-start-failed-control-group",
  "worker-start-failed-process",
  "worker-limit",
  "route-limit",
  "host-route-limit",
  "host-fault",
  "space-stuck",
]);

/** What clients meet when a space moves as planned. */
const MOVES = new Set([
  "topology-changed",
  "ownership-changed",
  "link-placement-older",
  "placement-went-back",
  "placement-older",
  "space-moved",
  "host-changed",
  "stream-refused",
  "subscription-stale",
]);

const LISTENER = "memory-router-listener";
const LINK = "memory-router-link";
const DIRECTORY = "memory-router-directory";

/** The reasons that the listener of a router's host logs, before a sign-in. */
const OF_LISTENER =
  /^(worker-(?!closed)|unauthenticated-limit|connection-rate|source-)/;

/** The reasons whose lines in the directory's journal name the space. */
const WITH_SPACE = new Set([
  ...MOVES,
  "directory-unavailable",
  "not-placed",
  "space-limit",
  "dial-failed",
  "link-refused",
  "link-lost",
  "link-unknown-host",
  "directory-overtaken-failed",
  "toolshed-denied",
  "missing-ticket",
  "invalid-request",
  "worker-closed",
  "space-unavailable",
  "relocation-queue-full",
  "relocation-deadline",
  "requeue-limit",
  "placement-limit",
  "stream-lost",
  "host-closing",
  "host-fault",
  "authority-lost",
  "subscription-not-live",
  "unknown-subject",
  "session-limit",
  "behind-busy",
  "space-stuck",
]);

/**
 * The programs on a router's host whose journals have lines on `reason`. The link
 * agent's name the client by its code of the day, and the directory's the space.
 */
export const unitsOf = (reason: string): string[] =>
  OF_LISTENER.test(reason)
    ? [LISTENER]
    : WITH_SPACE.has(reason)
    ? [DIRECTORY, LINK]
    : [LINK];

/** Whether the client was turned away. Other outcomes refuse nothing. */
export const turnedAway = ({ outcome }: RefusalLine): boolean =>
  outcome === "refused";

type WithReason = Pick<RefusalLine, "reason">;

export const allUrgent = (lines: readonly WithReason[]): boolean =>
  lines.length > 0 && lines.every(({ reason }) => URGENT.has(reason));

/**
 * `report` without the faults that need somebody at once, for what else it says.
 * The hourly count of clients that met a fault of ours has both, and a client can
 * have met both. Without those that met an urgent one, at least the rest remain.
 */
export function withoutUrgent(report: RouterHour): RouterHour {
  const all = report.refusals ?? [];
  const urgent = all.filter((line) => turnedAway(line) && allUrgent([line]));
  if (urgent.length === 0) return report;
  const refusals = all.filter((line) => !urgent.includes(line));
  const ofClients = (lines: readonly RefusalLine[]) =>
    lines.filter(({ group, scope }) => group === "ours" && scope === "principal");
  const others = ofClients(refusals.filter(turnedAway));
  const met = ofClients(urgent).reduce((sum, { clients }) => sum + clients, 0);
  const usage = new Map(report.usage);
  const key = usageKey("principal", "refused-by-us");
  const counted = usage.get(key);
  if (counted) {
    const scopes = others.length > 0 ? Math.max(0, counted.scopes - met) : 0;
    usage.set(key, { ...counted, scopes });
  }
  return { ...report, refusals, usage };
}

export const allMoves = (lines: readonly WithReason[]): boolean =>
  lines.length > 0 && lines.every(({ reason }) => MOVES.has(reason));

/** Whether `count` is so many, and such a part of a router's clients. */
export const reachesMany = ({ least, of }: Count): boolean =>
  least >= USAGE_MANY_CLIENTS && least >= USAGE_MANY_PART * of;

/** A fault that needs somebody at once. */
export interface Urgent {
  router: string;
  line: RefusalLine;
  status: Status;
}

/**
 * The faults that need somebody at once, of the last two hours and of a router's
 * last hour while that is recent: of each reason the ten minutes in which it met
 * the most clients. Each is red if it met many.
 */
export function urgentFaults(
  routers: readonly Router[],
  clientsOf: (report: RouterHour) => number,
  now: number,
): Urgent[] {
  const worst = new Map<string, Urgent>();
  for (const { name, hours, minutes } of routers) {
    const last = hours.at(-1);
    const isRecent = ({ written }: { written: number }) =>
      now - written <= COUNTS_MS;
    for (const line of minutes.refusals) {
      const { reason, clients: least, scope } = line;
      if (
        !URGENT.has(reason) || !turnedAway(line) || least === 0 ||
        !(isRecent(line) || last && line.from >= last.hour && isRecent(last))
      ) continue;
      const of = last && scope === "principal" ? clientsOf(last) : 0;
      const before = worst.get(reason);
      if (before && before.line.clients > least) continue;
      worst.set(reason, {
        router: name,
        line,
        status: reachesMany({ least, of }) ? "bad" : "warn",
      });
    }
  }
  return [...worst.values()];
}

/** What one reason did over the time that the page shows. */
export interface ReasonSum {
  reason: string;
  group: string;
  outcome: string;
  scope: string;

  /** The most clients, or addresses, of one router in ten minutes. */
  clients: number;
  requests: number;

  /** Its requests in the last hour in which a router wrote such lines. */
  lately: number;
  times: number;
  ends: Record<End, number>;
  longestMs?: number;

  /** When the last ten minutes began that had it. */
  last: number;
}

/** What a reason says of the system. */
export function saidBy(sum: ReasonSum): string {
  const { group, outcome } = sum;
  if (outcome === "would-refuse") return "only reported, not refused";
  if (group === "limit") return "a limit did its work";
  if (group !== "ours") return "not known";
  return allMoves([sum])
    ? "a space moved"
    : allUrgent([sum])
    ? "our own fault"
    : "our own fault, if it goes on";
}

const GROUP_ORDER = ["ours", "unknown", "limit"];

/**
 * What `routers` say of each reason, the faults of ours first and then the most
 * frequent. Requests of several lines add up, and clients do not. A request that
 * two reasons refused is in the sums of both.
 */
export function reasonSums(routers: readonly Router[]): ReasonSum[] {
  const lines = routers.flatMap(({ minutes }) => minutes.refusals);
  const newest = maxOf([0, ...routers.flatMap(({ minutes }) =>
    [...minutes.refusals, ...minutes.times].map(({ from }) => from)
  )]);
  const sums = new Map<string, ReasonSum>();
  for (const line of lines) {
    const { reason, group, outcome, scope, from } = line;
    const key = JSON.stringify([reason, outcome, scope]);
    const sum: ReasonSum = sums.get(key) ?? {
      reason,
      group,
      outcome,
      scope,
      clients: 0,
      requests: 0,
      lately: 0,
      times: 0,
      ends: {
        came_through: 0,
        refused_for_good: 0,
        end_unknown: 0,
        not_followed: 0,
      },
      last: from,
    };
    sum.clients = Math.max(sum.clients, line.clients);
    sum.requests += line.requests;
    sum.times += line.times;
    if (from > newest - 6 * TEN_MINUTES_MS) sum.lately += line.requests;
    for (const end of ENDS) sum.ends[end] += line.ends[end];
    if (line.longestMs !== undefined) {
      sum.longestMs = Math.max(sum.longestMs ?? 0, line.longestMs);
    }
    sum.last = Math.max(sum.last, from);
    sums.set(key, sum);
  }
  return [...sums.values()].sort((a, b) =>
    GROUP_ORDER.indexOf(a.group) - GROUP_ORDER.indexOf(b.group) ||
    b.requests - a.requests
  );
}

/** How many of `routers` count refusals by their reason. */
export const withReasons = (routers: readonly Router[]): number =>
  routers.filter(({ minutes }) => saysReasons(minutes)).length;
