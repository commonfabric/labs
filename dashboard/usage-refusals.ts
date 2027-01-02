/**
 * The kinds of refusal that the routers count, sorted by what each says: that a
 * limit did its work, that something of ours failed, or neither. In normal use
 * limits refuse many requests, so a number of refusals is no fault by itself.
 *
 * An hourly report has no reasons, only some of the kinds here. A router that
 * also says the reasons (`usage-reasons.ts`) has better kinds, made from those.
 */

import { maxOf } from "@commonfabric/collections/math";

import {
  USAGE_EARLY_USERS,
  USAGE_MANY_ADDRESSES,
  USAGE_MANY_CLIENTS,
  USAGE_TREND_HOURS,
  USAGE_UNKNOWN_PART,
} from "./config.ts";
import {
  type Count,
  HOUR_MS,
  type HourFinding,
  lastReports,
  type Router,
  type RouterRecord,
  usageKey,
} from "./router-usage.ts";
import { type RefusalLine, saysReasons } from "./router-minutes.ts";
import { STATUS_RANK, worstStatus } from "./tile-render-values.ts";
import type { Status } from "./types.ts";
import {
  allMoves,
  allUrgent,
  MOVES,
  movesOn,
  PLACEMENT,
  reachesMany,
  turnedAway,
} from "./usage-reasons.ts";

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
export const groupName = ({ id, group }: RefusalKind): string =>
  group === "ours" && id !== "no-answer"
    ? "our own fault, if it goes on"
    : GROUP_NAMES[group];

const README =
  "https://github.com/commonfabric/infra/blob/main/memory-router/README.md";

export interface RefusalKind {
  /** Its place on the details page. */
  id: string;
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

  /** What to say in place of `did` when a space that moves can be all of it. */
  didMoving?: string;

  /** What to say in place of `did`, with the reasons, of an urgent fault. */
  didAtOnce?: string;

  /** Which of the lines on reasons it counts. */
  of: (line: RefusalLine) => boolean;

  /**
   * Whether an older router counts it, without the reasons. Another kind with the
   * lines on the same refusals takes its place.
   */
  coarse?: true;

  /** Whether only the lines on reasons say it. */
  byReason?: true;

  /** Whether it is as ordinary as a limit, although its cause is not known. */
  ordinary?: true;

  /** Whether anybody on the internet can cause it, without a key. */
  strangers?: true;
}

const DIRECTORY = "memory-router-directory";
const LINK = "memory-router-link";

/** The limits on connections, which have a kind of their own. */
const CONNECTION_LIMITS = new Set([
  "key-connection-rate",
  "key-connections-open",
  "person-connections-open",
]);

/** Lines on refusals of `group` that `scope` met. */
const linesOf = (group: string, scope: string) => (line: RefusalLine) =>
  turnedAway(line) && line.group === group && line.scope === scope;

/** Lines on refusals of clients for a reason that `has`. */
const linesWith =
  (has: (reason: string) => boolean) => (line: RefusalLine) =>
    turnedAway(line) && line.scope === "principal" && has(line.reason);

const TOO_MANY_SIGN_INS = "authentication-rate";

const REASONS_LINK = {
  href: `${README}#refusals`,
  text: "what the reports count",
};

/** Every kind, those that are a fault of ours first. */
export const REFUSAL_KINDS: readonly RefusalKind[] = [
  {
    id: "refused-by-us",
    resource: "refused-by-us",
    scope: "principal",
    group: "ours",
    byReason: true,
    of: linesOf("ours", "principal"),
    didAtOnce: "had requests refused",
    name: "A fault of ours, or a space that moved",
    did: "had requests refused by a fault of ours",
    didMoving: "had requests refused as a space moved",
    meaning: "The service failed the client, or was moving its space.",
    right: "A space moves, and it ends within the hour.",
    wrong: "It goes on, or the reasons are not those of a move.",
    todo:
      "Look at the reasons, and read their lines in the journal of a router's host.",
    atFirst: "Nothing yet. It needs a look if it goes on in the next hour.",
    units: [DIRECTORY, LINK],
    grep: "request-refused|placement-denied",
    link: REASONS_LINK,
  },
  {
    id: "turned-away-by-us",
    resource: "turned-away-by-us",
    scope: "address",
    group: "ours",
    byReason: true,
    of: linesOf("ours", "address"),
    didAtOnce: "could not connect",
    name: "A router took no more connections",
    did: "were turned away before sign-in by a fault of ours",
    meaning:
      "The router had as many connections as it may, or could not serve a new one.",
    right: "Everybody connects again after a router started.",
    wrong: "It goes on. Then the router is full, or does not work.",
    todo:
      "See the reasons. If the router is full, add another or raise its limit.",
    units: ["memory-router-listener"],
    grep: "connection-dropped",
    link: REASONS_LINK,
  },
  {
    id: "no-answer",
    resource: "no-answer",
    scope: "principal",
    group: "ours",
    byReason: true,
    of: ({ outcome }) => outcome === "unanswered",
    name: "Most requests had no answer",
    did: "waited for an answer, and most requests had none",
    meaning:
      "In ten minutes, several clients waited long for their reads or for their saves. They left more requests without an answer than a router answered.",
    right: "A few people close a slow page at the same time.",
    wrong: "Many clients wait. Then the hosts of spaces do not answer.",
    todo:
      "Look at the hosts of spaces first. The router refused nothing, so its journal shows only whether its connections to them broke.",
    units: [DIRECTORY, LINK],
    grep: "stream-lost|link-lost|stream-stalled",
    link: { href: `${README}#response-times`, text: "what is measured" },
  },
  {
    id: "reason-unknown",
    resource: "reason-unknown",
    scope: "principal",
    group: "unknown",
    byReason: true,
    of: (line) =>
      linesOf("unknown", "principal")(line) && line.reason !== "host-refused",
    name: "A reason that does not say whose fault it is",
    did: "had requests refused for a reason that does not say whose fault it is",
    meaning: "A host was busy, or a request did not fit the client's session.",
    right: "One client sends what the service cannot take.",
    wrong: "Many clients meet it at once. Then something of ours failed.",
    todo:
      "Look at the reasons, and at the faults of ours of the same time. One can follow from the other.",
    units: [DIRECTORY, LINK],
    grep: "request-refused|placement-denied",
    link: REASONS_LINK,
  },
  {
    id: "host-refused",
    resource: "host-refused",
    scope: "principal",
    group: "unknown",
    byReason: true,
    ordinary: true,
    of: linesWith((reason) => reason === "host-refused"),
    name: "The host, or the space's own program, said no",
    did: "had requests that the host of a space, or the space's own program, refused",
    meaning:
      "The router passes the answer on and does not know why. A program in a space may refuse a save.",
    right: "A program checks what people enter.",
    wrong: "Many clients meet it at once, in programs that refused nothing before.",
    todo: "Read the journal of the space's host at that time.",
    units: [LINK],
    grep: "host-refused",
    link: REASONS_LINK,
  },
  {
    id: "reason-limit",
    resource: "reason-limit",
    scope: "principal",
    group: "limit",
    byReason: true,
    of: (line) =>
      linesOf("limit", "principal")(line) &&
      !CONNECTION_LIMITS.has(line.reason),
    name: "Another limit, or a block",
    did: "met a limit or a block",
    meaning: "One client asked for more than it may, or an operator blocked it.",
    right: "One program opens or asks for very much at once.",
    wrong: "An ordinary client meets it, or the block is of the wrong client.",
    todo:
      "See which limit it was. Then talk to the person, raise the limit, or end the block.",
    units: [LINK, DIRECTORY],
    grep: "stopped|space-limit|placement-limit|session-limit|session-route-limit",
    link: REASONS_LINK,
  },
  {
    id: "address-limit",
    resource: "address-limit",
    scope: "address",
    group: "limit",
    byReason: true,
    of: (line) =>
      linesOf("limit", "address")(line) && line.reason !== TOO_MANY_SIGN_INS,
    name: "Too many connections from one address",
    did: "were turned away before sign-in by a limit for one address",
    meaning: "One address opened more connections than the router permits.",
    right: "A scanner, or a program that connects again and again.",
    wrong: "Many people share one address, such as an office.",
    todo:
      "See which limit it was. If people say that they cannot connect, the limit is too low.",
    units: ["memory-router-listener"],
    grep: "source-",
    link: { href: `${README}#bounds`, text: "the router's limits" },
  },
  {
    id: "streams-refused-by-host",
    coarse: true,
    resource: "streams-refused-by-host",
    scope: "principal",
    group: "ours",
    of: linesWith((reason) => MOVES.has(reason) || reason === "requeue-limit"),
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
    coarse: true,
    resource: "refusals",
    scope: "principal",
    group: "unknown",
    of: linesWith((reason) =>
      PLACEMENT.has(reason) || reason === "renew-refused"
    ),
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
    coarse: true,
    resource: "route-limit-refusals",
    scope: "principal",
    group: "unknown",
    of: linesWith((reason) => reason.endsWith("route-limit")),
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
    of: linesWith((reason) => CONNECTION_LIMITS.has(reason)),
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
    id: "sign-ins-rate-limited",
    resource: "sign-ins-rate-limited",
    scope: "address",
    group: "limit",
    strangers: true,
    of: (line) =>
      linesOf("limit", "address")(line) && line.reason === TOO_MANY_SIGN_INS,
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
    strangers: true,
    of: linesOf("unknown", "address"),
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

/** What the clients of `met` met, in words. */
export const didText = ({ kind, moves }: Pick<Met, "kind" | "moves">): string =>
  moves && kind.didMoving || kind.did;

/** What several routers' records of one hour, or of the last ones, say. */
export interface Refusals {
  hour: number;

  /** The clients of all routers, where one of two counts twice, and the most of one. */
  clients: number;
  clientsLeast: number;

  /** What each router met of each kind. A kind without any is left out. */
  met: Met[];
}

const mostClients = (lines: readonly RefusalLine[]): number =>
  maxOf([0, ...lines.map(({ clients }) => clients)]);

const clientsOfAll = (lines: readonly RefusalLine[]): number =>
  lines.reduce((sum, { clients }) => sum + clients, 0);

/** At least how many met one kind in one hour, and the lines that say so. */
interface Counted {
  least: number;
  lines: RefusalLine[];
}

/**
 * At least how many met each kind: the hourly number, or the highest of a line,
 * because one client can be in several lines. An older hourly number has no
 * reasons. It counts for the kinds whose lines are on the same refusals: those of
 * its clients that are in no line of the other kinds met this one. When the lines
 * of several kinds have too few clients for it, it stays as a kind of its own.
 */
function countsIn({ report, lines }: RouterRecord): Map<RefusalKind, Counted> {
  const counts = new Map<RefusalKind, Counted>();
  const hourly = ({ scope, resource }: RefusalKind) =>
    report?.usage.get(usageKey(scope, resource))?.scopes;
  for (const kind of REFUSAL_KINDS.filter(({ coarse }) => !coarse)) {
    const own = lines.filter(kind.of);
    const least = Math.max(hourly(kind) ?? 0, mostClients(own));
    counts.set(kind, { least, lines: own });
  }
  for (const kind of REFUSAL_KINDS.filter(({ coarse }) => coarse)) {
    const least = hourly(kind) ?? 0;
    const same = [...counts].map(([other, count]) => {
      const exact = hourly(other) !== undefined;
      const clients = clientsOfAll(count.lines.filter(kind.of));
      // The lines can count a client again, and an hourly number does not.
      const most = exact ? Math.min(clients, count.least) : clients;
      return { exact, count, clients: most };
    }).filter(({ clients }) => clients > 0);
    const all = same.reduce((sum, { clients }) => sum + clients, 0);
    const told = all >= least || same.length === 1 && !same[0].exact;
    if (!told) counts.set(kind, { least, lines: [] });
    for (const { count, clients } of told ? same : []) {
      count.least = Math.max(count.least, least - (all - clients));
    }
  }
  return counts;
}

/** An hour in which a router had some of one kind, and those before it. */
interface Run {
  record: RouterRecord;
  count: Count;

  /** The first of the hours in a row that all had some. */
  since: number;

  /** Whether the router counted the hour before that, which then had none. */
  before: boolean;

  /** The hour before this one, if the router counted it. */
  previous?: { record: RouterRecord; count: Count };
}

/** The runs in one router's `records` of what `least` counts of `scope`. */
export function runsOf(
  scope: RefusalKind["scope"],
  least: (record: RouterRecord) => number,
  records: readonly RouterRecord[],
): Run[] {
  const runs: Run[] = [];
  let last: Run | undefined;
  for (const record of records) {
    const count = {
      least: least(record),
      of: record.had[scope],
      partly: !record.report,
    };
    const next = last && last.record.hour + HOUR_MS === record.hour
      ? last
      : undefined;
    const on = next && next.count.least > 0 ? next : undefined;
    last = {
      record,
      count,
      since: on?.since ?? record.hour,
      before: on?.before ?? next !== undefined,
      previous: next && { record: next.record, count: next.count },
    };
    if (count.least > 0) runs.push(last);
  }
  return runs;
}

/** What one router's record of an hour says of one kind of refusal. */
export interface Met extends Run {
  kind: RefusalKind;
  router: string;

  /** The most by one client, or from one address, where the reports say it. */
  most?: number;

  /** The lines on its reasons. */
  reasons: RefusalLine[];

  /** Whether all of them need somebody at once. */
  urgent: boolean;

  /** Whether a space that moves can be all of it. */
  moves: boolean;

  /** Whether these were turned away. A limit may only say that it would have. */
  acts: boolean;

  /** What it says in this hour. One hour alone can be a space that moved. */
  group: Group;
  status: Status;

  /** The urgent faults and the others apart, if the hour has both. */
  parts: Met[];
}

/** Whether the limits on connections of `router` refused at the time `at`. */
export const connectionsRefuse = (
  { settingsRead }: Router,
  at = Infinity,
): boolean =>
  settingsRead.findLast(({ written }) => written <= at)?.connections
    .enforce === true;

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

/** What `reasons` say, which are those of `met` or a part of them. */
function judged(
  met: Omit<Met, "urgent" | "moves" | "group" | "status" | "parts">,
): Met {
  const { kind, record, count, since, previous, reasons } = met;
  const urgent = allUrgent(reasons);
  const moves = kind.group === "ours" &&
    (kind.coarse || allMoves(reasons));
  const lasts = since < record.hour &&
    (reasons.length === 0 || !moves ||
      movesOn([...previous?.record.lines ?? [], ...reasons]));
  const group = moves && !lasts ? "moved" : kind.group;
  // A move that ended does not make another fault of this hour an old one.
  const many = previous !== undefined && reachesMany(previous.count) &&
    (moves || !allMoves(previous.record.lines.filter(kind.of)));
  return {
    ...met,
    urgent,
    moves,
    group,
    status: refusalStatus(
      kind.ordinary ? "limit" : group,
      count,
      urgent || lasts && many,
    ),
    parts: [],
  };
}

/**
 * `met` with its urgent faults and the others apart, if it has both. Those of its
 * clients that did not meet the one, by what its lines say, met the other. When
 * both together are worse than either alone, the one with more clients shows it.
 */
function parted(met: Met): Met {
  const is = (line: RefusalLine) => allUrgent([line]);
  const urgent = met.reasons.filter(is);
  const others = met.reasons.filter((line) => !is(line));
  if (urgent.length === 0 || others.length === 0) return met;
  const part = (reasons: RefusalLine[], rest: readonly RefusalLine[]) => {
    const least = Math.max(
      mostClients(reasons),
      met.count.least - clientsOfAll(rest),
    );
    return judged({ ...met, reasons, count: { ...met.count, least } });
  };
  const parts = [part(urgent, others), part(others, urgent)]
    .sort((a, b) => b.count.least - a.count.least);
  const status = worstStatus([met.status, ...parts.map((one) => one.status)]);
  if (parts.every((one) => one.status !== status)) parts[0].status = status;
  return { ...met, status, parts };
}

/**
 * Lets `met` say since when it has lasted by itself, where `last` is the one before
 * that is urgent too, or not either. An urgent fault after a space that moved is new.
 */
function alone(met: Met, last: Met | undefined): void {
  const on = last && last.record.hour + HOUR_MS === met.record.hour;
  met.since = on ? last.since : met.record.hour;
  met.before = on ? last.before : met.previous !== undefined;
}

/** What a router says of refusals in each of its records. */
type Seen = ReadonlyMap<RouterRecord, readonly Met[]>;

function seenBy(router: Router): Seen {
  const seen = new Map<RouterRecord, Met[]>();
  const counts = new Map(router.records.map((one) => [one, countsIn(one)]));
  for (const kind of REFUSAL_KINDS) {
    const runs = runsOf(
      kind.scope,
      (record) => counts.get(record)?.get(kind)?.least ?? 0,
      router.records,
    );
    const last = new Map<boolean, Met>();
    for (const run of runs) {
      const { record } = run;
      const met = judged({
        ...run,
        kind,
        router: router.name,
        most: record.report?.usage.get(usageKey(kind.scope, kind.resource))?.max,
        reasons: counts.get(record)?.get(kind)?.lines ?? [],
        acts: kind.resource !== "connections-past-limit" ||
          connectionsRefuse(router, record.written),
      });
      const whole = parted(met);
      for (const one of whole.parts.length > 0 ? whole.parts : [whole]) {
        alone(one, last.get(one.urgent));
        last.set(one.urgent, one);
      }
      seen.set(record, [...seen.get(record) ?? [], whole]);
    }
  }
  return seen;
}

/** The records of one router, with what it says of refusals in each. */
interface SeenRecords {
  seen: Seen;
  records: readonly RouterRecord[];
}

function refusalsIn(hour: number, routers: readonly SeenRecords[]): Refusals {
  const clients = routers.map(({ records }) =>
    maxOf([0, ...records.map(({ had }) => had.principal)])
  );
  const clientsLeast = maxOf([0, ...clients]);
  const met = routers.flatMap(({ seen, records }) =>
    records.flatMap((record) => seen.get(record) ?? []).map((one): Met => ({
      ...one,
      status: !one.acts
        ? "good"
        : one.kind.strangers
        ? signInStatus(one.count.least, clientsLeast)
        : one.status,
    }))
  );
  return { hour, clients: clients.reduce((a, b) => a + b, 0), clientsLeast, met };
}

/** The refusals in each hour that `routers` counted, oldest first. */
export function refusalHours(routers: readonly Router[]): Refusals[] {
  const hours = new Map<number, SeenRecords[]>();
  for (const router of routers) {
    const seen = seenBy(router);
    for (const record of router.records) {
      hours.set(record.hour, [
        ...hours.get(record.hour) ?? [],
        { seen, records: [record] },
      ]);
    }
  }
  return [...hours].sort(([a], [b]) => a - b)
    .map(([hour, records]) => refusalsIn(hour, records));
}

/**
 * The refusals in the last hour reported and since, or undefined when no router
 * counted any hour. `hour` is the one reported, or the last without a report.
 */
export function lastRefusals(
  routers: readonly Router[],
  now: number,
): Refusals | undefined {
  const reports = lastReports(routers, now);
  const hours = reports.length > 0
    ? reports.map(({ report }) => report.hour)
    : routers.flatMap(({ records }) => records.at(-1)?.hour ?? []);
  if (hours.length === 0) return undefined;
  const hour = maxOf(hours);
  const last = new Set(reports.map(({ report }) => report));
  return refusalsIn(
    hour,
    routers.map((router) => ({
      seen: seenBy(router),
      records: router.records.filter((record) =>
        record.hour >= hour || record.report && last.has(record.report)
      ),
    })),
  );
}

/**
 * The count of the router where the most met one of `met`. Clients of several
 * routers can be the same, so of all routers it is at least so many.
 */
export const highest = (met: readonly Met[]): Count | undefined =>
  met.map(({ count }) => count)
    .sort((a, b) => b.least - a.least || a.of - b.of)[0];

/**
 * The worst of `met`, which are of one kind: by its status, then the one under way
 * now, then by whether it is a fault, for how long it has lasted, and how many met
 * it.
 */
export const worstOf = (met: readonly Met[]): Met | undefined =>
  met.toSorted((a, b) =>
    STATUS_RANK[b.status] - STATUS_RANK[a.status] ||
    b.record.hour - a.record.hour ||
    GROUPS.indexOf(a.group) - GROUPS.indexOf(b.group) ||
    a.since - b.since ||
    b.count.least - a.count.least
  )[0];

/** Those of `met` in which clients that had signed in were turned away. */
export const ofClients = ({ met }: Refusals): Met[] =>
  met.filter(({ kind, acts }) =>
    acts && kind.scope === "principal" && kind.id !== "no-answer"
  );

/** The kinds that `routers` can report, by whether they say the reasons. */
export function kindsOf(routers: readonly Router[]): RefusalKind[] {
  const saying = routers.filter(({ minutes }) => saysReasons(minutes)).length;
  const met = new Set(
    refusalHours(routers).flatMap((hour) => hour.met.map(({ kind }) => kind)),
  );
  return REFUSAL_KINDS.filter((kind) =>
    met.has(kind) ||
    (kind.coarse ? saying < routers.length : !kind.byReason || saying > 0)
  );
}

/** What the last hour says of `kind`, for its line in a table. */
export function kindLast(
  kind: RefusalKind,
  last: Refusals | undefined,
  routers: readonly Router[],
): {
  acts: boolean;
  count: number;
  most: number;
  group?: Group;
  status: Status;
} {
  const all = last?.met.filter((one) => one.kind === kind) ?? [];
  const acting = all.filter(({ acts }) => acts);
  const acts = acting.length > 0 ||
    kind.resource !== "connections-past-limit" ||
    all.length === 0 && routers.some((router) => connectionsRefuse(router));
  const met = acting.length > 0 ? acting : all;
  const worst = worstOf(met);
  return {
    acts,
    count: highest(met)?.least ?? 0,
    most: maxOf([0, ...met.map(({ most }) => most ?? 0)]),
    group: worst?.group,
    status: worst?.status ?? "good",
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
    ).map(({ kind, count, status, record, moves }): HourFinding => {
      const number = refusedText(kind, count.least);
      const several = kind.scope === "address" ? "addresses" : "clients";
      return {
        kind: USAGE_EARLY_USERS && !kind.ordinary || status === "bad"
          ? "past"
          : "near",
        topic: "limit",
        what: `${number} ${didText({ kind, moves })}`,
        hour,
        written: record.written,
        until: record.until,
        about: kind.id,
        always: `some ${several} ${kind.did}`,
        number,
      };
    })
  );
