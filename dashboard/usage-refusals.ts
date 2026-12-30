/**
 * The kinds of refusal that the routers count, sorted by what each says: that a
 * limit did its work, that something of ours failed, or neither. In normal use
 * limits refuse many requests, so a number of refusals is no fault by itself.
 *
 * The routers report no reason, only the kinds here. Their journals have the
 * reasons, which the infra repository's `memory-router/README.md` lists.
 */

import { maxOf } from "@commonfabric/collections/math";

import {
  USAGE_EARLY_USERS,
  USAGE_MANY_ADDRESSES,
  USAGE_MANY_CLIENTS,
  USAGE_MANY_PART,
  USAGE_TREND_HOURS,
  USAGE_UNKNOWN_PART,
} from "./config.ts";
import {
  type Count,
  HOUR_MS,
  type HourFinding,
  lastReports,
  type Router,
  type RouterHour,
  usageKey,
} from "./router-usage.ts";
import { worstStatus } from "./tile-render-values.ts";
import type { Status } from "./types.ts";

/** What a refusal says of the system. */
export type Group = "ours" | "moved" | "unknown" | "limit";
export const GROUPS: readonly Group[] = ["ours", "moved", "unknown", "limit"];

export const GROUP_NAMES: Record<Group, string> = {
  ours: "our own fault",
  moved: "a space moved, probably",
  unknown: "not known",
  limit: "a limit did its work",
};

/** What a kind says before it is known whether it goes on. */
export const groupName = (group: Group): string =>
  group === "ours" ? "our own fault, if it goes on" : GROUP_NAMES[group];

const README =
  "https://github.com/commonfabric/infra/blob/main/memory-router/README.md";

export interface RefusalKind {
  /** Its place on the details page. */
  id: string;
  resource: string;
  scope: "principal" | "address";

  /** Whether only those count that had not signed in. */
  beforeSignIn?: true;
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
    id: "streams-refused-by-host",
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
    atFirst: "Nothing yet. It needs a look if it goes on in the next hour.",
    units: [DIRECTORY],
    grep: "stream-refused|ownership-changed|requeue-limit",
    link: {
      href: `${README}#placement-and-ownership`,
      text: "how spaces are placed",
    },
  },
  {
    id: "refusals",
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
    id: "route-limit-refusals",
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
    id: "connections-past-limit",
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
    id: "refused-before-sign-in",
    resource: "refusals",
    scope: "address",
    beforeSignIn: true,
    group: "unknown",
    name: "Refused before sign-in",
    did: "had requests refused before sign-in",
    meaning: "The router refused a request of a client that had not signed in.",
    right: "A stranger or a scanner tries the router.",
    wrong: "Many addresses meet it, or nobody can sign in.",
    todo:
      "Read the reasons in the journal of a router's host, and see whether clients sign in.",
    units: [DIRECTORY, LINK],
    grep: "memory-router-placement|session-renew-refused",
    link: { href: `${README}#usage-counts`, text: "what is counted" },
  },
  {
    id: "sign-ins-rate-limited",
    resource: "sign-ins-rate-limited",
    scope: "address",
    group: "limit",
    name: "Too many sign-ins from one address",
    did: "had sign-ins refused, because too many came at once",
    meaning: "The router refuses the sign-in before it reads it.",
    right: "Somebody tries many keys.",
    wrong: "Many people share one address, such as an office.",
    todo:
      "See in the journal how many were refused, and when. It names no address, so it cannot show whether people share one. If people say that they cannot sign in, the limit is too low.",
    units: [LINK],
    grep: "authentication-rate",
    link: { href: `${README}#bounds`, text: "the router's limits" },
  },
  {
    id: "sign-ins-failed",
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

/** What one router's report on an hour says of one kind of refusal. */
export interface Met {
  kind: RefusalKind;
  router: string;
  report: RouterHour;
  count: Count;

  /** The most by one client, or from one address. */
  most: number;

  /** Whether these were turned away. A limit may only say that it would have. */
  acts: boolean;

  /** The first of the hours in a row that all had some. */
  since: number;

  /** Whether the router reported the hour before that, which then had none. */
  before: boolean;

  /** What it says in this hour. One hour alone can be a space that moved. */
  group: Group;
  status: Status;
}

/** What several routers' reports on one hour say of refusals. */
export interface Refusals {
  hour: number;

  /** The most clients of one router. */
  served: number;

  /** What each router met of each kind. A kind without any is left out. */
  met: Met[];
}

/** How many scopes of one kind used anything in the hour of `report`. */
const scopesOf = ({ usage }: RouterHour, scope: string): number =>
  maxOf([
    0,
    ...[...usage].map(([key, one]) =>
      key.startsWith(usageKey(scope, "")) ? one.scopes : 0
    ),
  ]);

type Counted = Pick<RefusalKind, "scope" | "resource" | "beforeSignIn">;

function countIn(
  { scope, resource, beforeSignIn }: Counted,
  report: RouterHour,
): Count & { most: number } {
  const said = (of: string) => report.usage.get(usageKey(of, resource));
  // A client that signed in counts for its address too.
  const usage = beforeSignIn && (said("principal")?.scopes ?? 0) > 0
    ? undefined
    : said(scope);
  return {
    least: usage?.scopes ?? 0,
    of: scopesOf(report, scope),
    most: usage?.max ?? 0,
  };
}

/** Since when `router` has had some of `kind` in every hour up to `report`. */
export function runOf(kind: Counted, router: Router, report: RouterHour) {
  const at = (hour: number) => router.hours.find((one) => one.hour === hour);
  let since = report.hour;
  let before = at(since - HOUR_MS);
  while (before && countIn(kind, before).least > 0) {
    since = before.hour;
    before = at(since - HOUR_MS);
  }
  return { since, before: before !== undefined };
}

/** Whether the limits on connections of `router` refused at the time `at`. */
export const connectionsRefuse = (
  { settingsRead }: Router,
  at = Infinity,
): boolean =>
  settingsRead.findLast(({ written }) => written <= at)?.connections
    .enforce === true;

const reachesMany = ({ least, of }: Count) =>
  least >= USAGE_MANY_CLIENTS && least >= USAGE_MANY_PART * of;

/**
 * How bad it is that `count` clients met a refusal of `group`. A fault of ours
 * is red when it reaches many in two hours in a row (`lasts`). An unknown cause
 * is red when it reaches so many that it looks like an outage. A limit that
 * refuses many at once is probably wrong.
 */
export function refusalStatus(
  group: Group,
  count: Count,
  lasts = false,
): Status {
  if (count.least === 0) return "good";
  switch (group) {
    case "limit":
      return reachesMany(count) ? "warn" : "good";
    case "ours":
      return lasts && reachesMany(count) ? "bad" : "warn";
    case "moved":
      return "warn";
    case "unknown":
      return count.least >= USAGE_MANY_CLIENTS &&
          count.least >= USAGE_UNKNOWN_PART * count.of
        ? "bad"
        : "warn";
  }
}

/**
 * How bad it is that sign-ins from `addresses` addresses did not succeed while
 * `served` clients were served. Strangers can cause a few.
 */
export function signInStatus(addresses: number, served: number): Status {
  if (addresses === 0) return "good";
  const many = addresses >= USAGE_MANY_ADDRESSES;
  if (served === 0) return many ? "bad" : "warn";
  return many ? "warn" : "good";
}

function metIn(
  kind: RefusalKind,
  router: Router,
  report: RouterHour,
  served: number,
): Met[] {
  const { least, of, most } = countIn(kind, report);
  if (least === 0) return [];
  const count = { least, of };
  const acts = kind.resource !== "connections-past-limit" ||
    connectionsRefuse(router, report.written);
  const run = runOf(kind, router, report);
  const previous = router.hours.find((one) =>
    one.hour === report.hour - HOUR_MS
  );
  const lasts = previous !== undefined && reachesMany(countIn(kind, previous));
  const group = kind.group === "ours" && run.since === report.hour
    ? "moved"
    : kind.group;
  const status = !acts
    ? "good"
    : kind.scope === "address"
    ? signInStatus(least, served)
    : refusalStatus(group, count, lasts);
  return [{
    kind,
    router: router.name,
    report,
    count,
    most,
    acts,
    ...run,
    group,
    status,
  }];
}

function refusalsIn(
  hour: number,
  reports: readonly { router: Router; report: RouterHour }[],
): Refusals {
  const served = maxOf([
    0,
    ...reports.map(({ report }) => scopesOf(report, "principal")),
  ]);
  return {
    hour,
    served,
    met: REFUSAL_KINDS.flatMap((kind) =>
      reports.flatMap(({ router, report }) =>
        metIn(kind, router, report, served)
      )
    ),
  };
}

/** The refusals in each hour that `routers` reported, oldest first. */
export function refusalHours(routers: readonly Router[]): Refusals[] {
  const hours = new Map<number, { router: Router; report: RouterHour }[]>();
  for (const router of routers) {
    for (const report of router.hours) {
      hours.set(report.hour, [
        ...hours.get(report.hour) ?? [],
        { router, report },
      ]);
    }
  }
  return [...hours].sort(([a], [b]) => a - b)
    .map(([hour, reports]) => refusalsIn(hour, reports));
}

/** The refusals in the last hour reported, or undefined without a report. */
export function lastRefusals(
  routers: readonly Router[],
  now: number,
): Refusals | undefined {
  const last = lastReports(routers, now);
  if (last.length === 0) return undefined;
  return refusalsIn(
    maxOf(last.map(({ report }) => report.hour)),
    last.flatMap(({ router, report }) => {
      const of = routers.find(({ name }) => name === router);
      return of ? [{ router: of, report }] : [];
    }),
  );
}

/**
 * The count of the router where the most met one of `met`. Clients of several
 * routers can be the same, so of all routers it is at least so many.
 */
export const highest = (met: readonly Met[]): Count | undefined =>
  met.map(({ count }) => count)
    .sort((a, b) => b.least - a.least || a.of - b.of)[0];

/** Those of `met` in which clients that had signed in were turned away. */
export const ofClients = ({ met }: Refusals): Met[] =>
  met.filter(({ kind, acts }) => acts && kind.scope === "principal");

/** What the last hour says of `kind`, for its line in a table. */
export function kindLast(
  kind: RefusalKind,
  last: Refusals | undefined,
  routers: readonly Router[],
): { acts: boolean; count: number; most: number; status: Status } {
  const all = last?.met.filter((one) => one.kind === kind) ?? [];
  const acting = all.filter(({ acts }) => acts);
  const acts = acting.length > 0 ||
    kind.resource !== "connections-past-limit" ||
    all.length === 0 && routers.some((router) => connectionsRefuse(router));
  const met = acting.length > 0 ? acting : all;
  return {
    acts,
    count: highest(met)?.least ?? 0,
    most: maxOf([0, ...met.map(({ most }) => most)]),
    status: worstStatus(met.map(({ status }) => status)),
  };
}

/** Whether refusals rise, from the last hours and the same number before. */
export function trend(hours: readonly number[]): string {
  if (hours.length < 2 * USAGE_TREND_HOURS) return "too few hours to say";
  const sum = (some: readonly number[]) => some.reduce((a, b) => a + b, 0);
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
export const refusalFindings = (router: Router): HourFinding[] =>
  refusalHours([router]).flatMap(({ hour, met }) =>
    met.filter(({ kind: { resource } }) =>
      resource !== "connections-past-limit" && resource !== "sign-ins-failed"
    ).map(({ kind, count, status, report }): HourFinding => {
      const number = refusedText(kind, count.least);
      const several = kind.scope === "address" ? "addresses" : "clients";
      return {
        kind: USAGE_EARLY_USERS || status === "bad" ? "past" : "near",
        topic: "limit",
        what: `${number} ${kind.did}`,
        hour,
        written: report.written,
        about: kind.id,
        always: `some ${several} ${kind.did}`,
        number,
      };
    })
  );
