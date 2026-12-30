/**
 * The kinds of refusal that the routers count, sorted by what each says: that a
 * limit did its work, that something of ours failed, or neither. In normal use
 * limits refuse many requests, so a number of refusals is no fault by itself.
 *
 * The routers report no reason, only the kinds here. Their journals have the
 * reasons, which the infra repository's `memory-router/README.md` lists.
 */

import { maxOf, minOf } from "@commonfabric/collections/math";

import {
  USAGE_EARLY_USERS,
  USAGE_MANY_CLIENTS,
  USAGE_MANY_PART,
  USAGE_TREND_HOURS,
} from "./config.ts";
import {
  type Count,
  type HourFinding,
  lastReports,
  type Router,
  type RouterHour,
  usageKey,
} from "./router-usage.ts";
import type { Status } from "./types.ts";

/** What a refusal says of the system. */
export type Group = "ours" | "unknown" | "limit";
export const GROUPS: readonly Group[] = ["ours", "unknown", "limit"];

export const GROUP_NAMES: Record<Group, string> = {
  ours: "our own fault",
  unknown: "not known",
  limit: "a limit did its work",
};

const README =
  "https://github.com/commonfabric/infra/blob/main/memory-router/README.md";

export interface RefusalKind {
  resource: string;
  scope: "principal" | "address";
  group: Group;
  name: string;

  /** What clients had, after their number. */
  did: string;
  meaning: string;
  right: string;
  wrong: string;

  /** What to do about it, and which lines of a router's journal show more. */
  todo: string;

  /** What to do instead while it has lasted for one hour alone. */
  atFirst?: string;
  units: readonly string[];
  grep: string;
  link: { href: string; text: string };
}

const DIRECTORY = "memory-router-directory";
const LINK = "memory-router-link";

/** Every kind, those that are a fault of ours first. */
export const REFUSAL_KINDS: readonly RefusalKind[] = [
  {
    resource: "streams-refused-by-host",
    scope: "principal",
    group: "ours",
    name: "The host of a space refused",
    did: "had a stream refused by the host of a space",
    meaning:
      "In most cases the space moved to another host. The router sends the writes again, and asks the client to repeat the rest.",
    right: "A space moves, and it ends within the hour.",
    wrong: "It goes on. Then spaces move too often, or a host refuses its own.",
    todo:
      "Find which spaces move. The journal shows only the requests that failed because of it, so it can show nothing.",
    atFirst: "Nothing yet. It is a fault only if it goes on.",
    units: [DIRECTORY],
    grep: "stream-refused|ownership-changed|requeue-limit",
    link: {
      href: `${README}#placement-and-ownership`,
      text: "how spaces are placed",
    },
  },
  {
    resource: "refusals",
    scope: "principal",
    group: "unknown",
    name: "Told to try again, or past the limit of spaces",
    did: "had requests refused, or had to try again",
    meaning:
      "A space is moving, a host or the directory is away, or a client is past its limit of spaces. The reports do not say which.",
    right: "One client opened more spaces than one connection may.",
    wrong: "Many clients meet it at once. Then a host or the directory failed.",
    todo:
      "Read the reasons in the journal of a router's host. Many with one reason point to a host or to the directory, not to a client. The lines are fewer than the refusals, because repeats are counted together. Those with not-placed are not among the refusals here.",
    units: [DIRECTORY, LINK],
    grep: "memory-router-placement|session-renew-refused",
    link: {
      href: `${README}#placement-and-ownership`,
      text: "what each reason means",
    },
  },
  {
    resource: "route-limit-refusals",
    scope: "principal",
    group: "unknown",
    name: "Too many streams",
    did: "could not open a further stream to a host",
    meaning:
      "A session, the host of a space, or the whole router has as many streams as it may. The reports do not say which.",
    right: "One program opens very many spaces at once.",
    wrong: "Many clients meet it. Then a host or the router is full, which is a fault of ours, or the limit is too low.",
    todo:
      "See which limit it was. A line names the host, not the client. With session-route-limit, one program has too many. With host-route-limit or route-limit, spaces must move to other hosts, or the limit must rise.",
    units: [LINK],
    grep: "route-limit",
    link: { href: `${README}#bounds`, text: "the router's limits" },
  },
  {
    resource: "connections-past-limit",
    scope: "principal",
    group: "limit",
    name: "Too many connections of one key",
    did: "opened more connections than the limit permits",
    meaning: "A key connects too often, or has too many connections open.",
    right: "A program connects again and again without a pause.",
    wrong: "A person with many windows, or one key that many programs share.",
    todo:
      "Find the key in the journal of a router's host. Then talk to the person, raise the limit, or block the client.",
    units: [LINK],
    grep: "key-connection-rate|key-connections-open",
    link: {
      href: `${README}#the-limits-on-connections`,
      text: "the limits on connections",
    },
  },
  {
    resource: "sign-ins-rate-limited",
    scope: "address",
    group: "limit",
    name: "Too many sign-ins from one address",
    did: "had sign-ins refused, because too many came at once",
    meaning: "The router refuses the sign-in before it reads it.",
    right: "Somebody tries many keys.",
    wrong: "Many people share one address, such as an office.",
    todo:
      "See in the journal whether the address also has sign-ins that succeed. If it has, the limit is too low for it.",
    units: [LINK],
    grep: "authentication-rate",
    link: { href: `${README}#bounds`, text: "the router's limits" },
  },
  {
    resource: "sign-ins-failed",
    scope: "address",
    group: "unknown",
    name: "Sign-in failed",
    did: "had sign-ins that failed",
    meaning: "The client did not prove its key.",
    right: "A stranger or a scanner tries the router.",
    wrong: "A client of ours has a fault, or its clock is wrong.",
    todo:
      "See in the journal why the sign-ins failed, and whether they began with a new version of a client.",
    units: [LINK],
    grep: "session-refused",
    link: { href: `${README}#usage-counts`, text: "what is counted" },
  },
];

/** `count` of those that `kind` counts, such as "2 addresses". */
export function refusedText(
  { scope, resource }: RefusalKind,
  count: number,
): string {
  const [one, several] = scope === "address"
    ? ["address", "addresses"]
    : resource === "connections-past-limit"
    ? ["key", "keys"]
    : ["client", "clients"];
  return `${count} ${count === 1 ? one : several}`;
}

/** How many met one kind of refusal in one hour. */
export interface Refused {
  hour: number;
  count: Count;

  /** The most by one client, or from one address. */
  most: number;
}

/** What several routers' reports on one hour say of `kind`. */
function refusedIn(
  { scope, resource }: RefusalKind,
  hour: number,
  reports: readonly RouterHour[],
): Refused {
  const said = reports.map(({ usage }) => usage.get(usageKey(scope, resource)));
  const least = maxOf([0, ...said.map((usage) => usage?.scopes ?? 0)]);
  const scopes = reports.filter((_, index) =>
    (said[index]?.scopes ?? 0) === least
  ).map(({ usage }) =>
    maxOf([
      0,
      ...[...usage].map(([key, one]) =>
        key.startsWith(usageKey(scope, "")) ? one.scopes : 0
      ),
    ])
  );
  return {
    hour,
    count: { least, of: minOf(scopes) },
    most: maxOf([0, ...said.map((usage) => usage?.max ?? 0)]),
  };
}

/** What each hour that `routers` reported says of `kind`, oldest first. */
export function refusedHours(
  kind: RefusalKind,
  routers: readonly Router[],
): Refused[] {
  const hours = new Map<number, RouterHour[]>();
  for (const report of routers.flatMap((router) => router.hours)) {
    hours.set(report.hour, [...hours.get(report.hour) ?? [], report]);
  }
  return [...hours].sort(([a], [b]) => a - b)
    .map(([hour, reports]) => refusedIn(kind, hour, reports));
}

/** What the last hour reported says of `kind`. */
export function refusedLast(
  kind: RefusalKind,
  routers: readonly Router[],
  now: number,
): Refused | undefined {
  const reports = lastReports(routers, now).map(({ report }) => report);
  return reports.length === 0
    ? undefined
    : refusedIn(kind, maxOf(reports.map(({ hour }) => hour)), reports);
}

/** Whether the limits on connections refuse at any of `routers`. */
export const connectionsRefuse = (routers: readonly Router[]): boolean =>
  routers.some(({ settingsRead }) =>
    settingsRead.at(-1)?.connections.enforce === true
  );

/** Whether `kind` turns anybody away, or only says that it would have. */
export const refuses = (
  { resource }: RefusalKind,
  routers: readonly Router[],
): boolean =>
  resource !== "connections-past-limit" || connectionsRefuse(routers);

const reachesMany = ({ least, of }: Count) =>
  least >= USAGE_MANY_CLIENTS && least >= USAGE_MANY_PART * of;

/**
 * How bad it is that `count` met a refusal of `group`. Only a fault of ours is
 * red. A limit that refuses many at once is probably wrong.
 */
export function refusalStatus(group: Group, count: Count): Status {
  if (count.least === 0) return "good";
  if (group === "limit") return reachesMany(count) ? "warn" : "good";
  return group === "ours" && reachesMany(count) ? "bad" : "warn";
}

/** Whether refusals rise, from the last hours and the same number before. */
export function trend(hours: readonly Refused[]): string {
  if (hours.length < 2 * USAGE_TREND_HOURS) return "too few hours to say";
  const sum = (some: readonly Refused[]) =>
    some.reduce((all, { count }) => all + count.least, 0);
  const last = sum(hours.slice(-USAGE_TREND_HOURS));
  const before = sum(hours.slice(-2 * USAGE_TREND_HOURS, -USAGE_TREND_HOURS));
  if (last + before === 0) return "none lately";
  if (last > 1.25 * before) return "rising";
  return last < 0.75 * before ? "falling" : "steady";
}

/**
 * The hours in which `router` refused clients, for the history. Failed sign-ins
 * are left out, since anybody on the internet can cause them. The limits on
 * connections have findings of their own.
 */
export const refusalFindings = ({ hours }: Router): HourFinding[] =>
  REFUSAL_KINDS.filter(({ resource }) =>
    resource !== "connections-past-limit" && resource !== "sign-ins-failed"
  ).flatMap((kind) =>
    hours.flatMap((report): HourFinding[] => {
      const { hour, written } = report;
      const { count } = refusedIn(kind, hour, [report]);
      if (count.least === 0) return [];
      const number = refusedText(kind, count.least);
      const several = kind.scope === "address" ? "addresses" : "clients";
      const look = USAGE_EARLY_USERS ||
        refusalStatus(kind.group, count) === "bad";
      return [{
        kind: look ? "past" : "near",
        topic: "limit",
        what: `${number} ${kind.did}`,
        hour,
        written,
        about: kind.resource,
        always: `some ${several} ${kind.did}`,
        number,
      }];
    })
  );
