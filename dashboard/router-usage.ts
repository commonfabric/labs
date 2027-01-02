/**
 * Reads the hourly usage reports of the Memory routers, which the router
 * usage tile and its page draw.
 *
 * A router writes a report line for each kind of scope (everything together,
 * principals, addresses, spaces) and resource when an hour has ended, and a
 * line at once when everything together passes a ceiling, and when something
 * else comes of its settings file. Cloud Logging copies
 * the lines to a BigQuery table for each deployment. No line names a client,
 * an address or a space. The infra repository's `memory-router/README.md`
 * defines the fields. `router-minutes.ts` reads the lines on ten minutes.
 *
 * A router writes an hour's report when the next use arrives, so an idle one
 * reports its last hour late. One that restarts reports an hour in parts. The
 * bytes and requests of everything together add up over the parts. For any
 * other number the highest part stands for the hour, as in that repository's
 * `memory-router/scripts/usage_report.py`.
 */

import { maxOf, minOf } from "@commonfabric/collections/math";

import {
  ROUTER_USAGE_HOURS,
  USAGE_HISTORY_DAYS,
  USAGE_MANY_CLIENTS,
  USAGE_NEAR,
} from "./config.ts";
import { isTableName, tableRows } from "./gcp.ts";
import {
  CLOCK_MS,
  type Minutes,
  noMinutes,
  numberIn,
  readMinutes,
  type RefusalLine,
  TEN_MINUTES_MS,
  textIn,
  unanswered,
} from "./router-minutes.ts";
import type { Status } from "./types.ts";

export const HOUR_MS = 3_600_000;

/**
 * How long a line counts after it was written. A router that is idle, or that
 * was replaced, writes no newer one.
 */
export const COUNTS_MS = 2 * HOUR_MS;

/**
 * How long a router's word on its settings file counts. It ends a day before
 * the lines are too old to be read, because older lines say when a router
 * started.
 */
const SETTINGS_COUNT_MS = (ROUTER_USAGE_HOURS - 24) * HOUR_MS;

/** The least that a router counts of an hour it ran in from start to end. */
export const WHOLE_HOUR_SECS = 3599;

/** What a report says of one kind of scope and resource in one hour. */
export interface Usage {
  /** How many scopes used the resource. */
  scopes: number;
  median: number;
  p99: number;
  max: number;

  /** How many scopes passed the ceiling. */
  past: number;

  /** How many totals were dropped, or spaces left out. */
  uncounted: number;

  /** The ceiling, from a router that reports it and has one. */
  ceiling?: number;
}

/** One router's report on one hour. */
export interface RouterHour {
  /** When the hour began, in milliseconds. */
  hour: number;

  /** When the last line of the report was written, in milliseconds. */
  written: number;

  /** How many seconds of the hour were counted, in all its parts. */
  covered: number;

  /** By scope and resource, as `usageKey` joins them. */
  usage: Map<string, Usage>;
}

/**
 * What all lines of one router say of the clients in one hour. Each number is the
 * largest that a line gives, so there were at least so many.
 */
export interface RouterRecord {
  hour: number;

  /** When the report was written, or without one the last line. */
  written: number;

  /** The hourly report, which a router that still counts has not written yet. */
  report?: RouterHour;

  /** Until when the lines reach, if there is no report. */
  until?: number;

  /** The refusals by reason, and the ten minutes that `unanswered()` takes. */
  lines: RefusalLine[];

  /** How many clients and addresses the router had. */
  had: Record<"principal" | "address", number>;
}

/** One router's reports, oldest hour first. */
export interface Router {
  name: string;
  hours: RouterHour[];

  /** The hours that it reported, and those of which it wrote only other lines. */
  records: RouterRecord[];

  /** Each time everything together passed a ceiling. */
  ceilingsPassed: { hour: number; written: number; resource: string }[];

  /** What last came of the router's settings file, if it has one. */
  settings?: Settings;

  /** Each line on the settings file, oldest first. */
  settingsRead: SettingsRead[];

  /** When the router started, if its first line shows a start. */
  started?: number;

  /** Its lines on tens of minutes. */
  minutes: Minutes;
}

/** What a router's line on its settings file says. */
export interface SettingsRead {
  result: string;

  /** The digest of the file, or nothing without a file. */
  file: string;
  written: number;

  /** Whether settings hold. A router that starts without a file has none. */
  inForce: boolean;

  /** The limits on connections that hold, by the names in the file. */
  connections: Record<string, unknown>;

  /** The blocks that held, from a router that says so. */
  blocks?: Blocks;
}

/** How many blocks hold, and when the first of them end. */
export interface Blocks {
  held: number;
  ends: number[];
}

/** What last came of a router's settings file. */
export interface Settings {
  result: string;

  /** When the router first said so, with no other result since. */
  since: number;

  /** When it last said so. */
  written: number;
}

/** The routers of one deployment, by name. */
export interface Deployment {
  name: string;
  routers: Router[];
}

export interface RouterUsage {
  deployments: Deployment[];

  /** When each line was written that was damaged on the way, and left out. */
  damaged: number[];
}

/** The reports of every table in the last `ROUTER_USAGE_HOURS`. */
export interface RecentUsage extends RouterUsage {
  /** The tables that hold no hourly report. */
  silent: string[];
}

export interface AllUsage extends RecentUsage {
  /**
   * The lines of the last `USAGE_HISTORY_DAYS`. Of the hourly lines from before
   * the last `ROUTER_USAGE_HOURS`, it has only those that an event may need.
   */
  history: RouterUsage;

  /** The Google Cloud project of the tables, where the routers run too. */
  project?: string;
}

export const usageKey = (scope: string, resource: string): string =>
  `${scope} ${resource}`;

/** Whether the parts of an hour add up to the whole. */
const ADDS_UP = new Set([
  usageKey("everything", "bytes-from-client"),
  usageKey("everything", "bytes-to-client"),
  usageKey("everything", "requests"),
]);

/**
 * The tables in `raw`, which holds `project.dataset.table` names separated by
 * commas. Throws on a name of another shape, since each goes into a query.
 */
export function usageTables(raw: string | undefined): string[] {
  const tables = (raw ?? "").split(",").map((name) => name.trim())
    .filter(Boolean);
  for (const table of tables) {
    if (!isTableName(table)) {
      throw new Error("ROUTER_USAGE_TABLES holds a name that is no table");
    }
  }
  return tables;
}

/** The SQL for a field of a line, whose quotation marks may be escaped. */
const field = (name: string, value: string) =>
  String.raw`REGEXP_EXTRACT(textPayload, r'\b${name}\\?":(${value})')`;

/**
 * The SQL for whether an hourly line says nothing that an event needs. A line
 * on a part of an hour is kept, because only the parts together may come near a
 * limit. So is one on a settings file that the router did not take.
 */
const QUIET = `REGEXP_CONTAINS(textPayload, 'memory-router-usage-hour') ` +
  `AND NOT REGEXP_CONTAINS(textPayload, 'connections-past-limit|refus|rate-limited') ` +
  String.raw`AND NOT REGEXP_CONTAINS(textPayload, r'\bsettings\\?":\\?"[^a]') ` +
  `AND SAFE_CAST(${field("covered_secs", "[0-9]+")} AS INT64) >= ${WHOLE_HOUR_SECS} ` +
  `AND ${field("past_ceiling", "[0-9]+")} = '0' ` +
  `AND ${field("uncounted", "[0-9]+")} = '0' ` +
  `AND (${field("ceiling", "[0-9]+")} IS NULL ` +
  `OR SAFE_CAST(${field("max", "[0-9]+")} AS FLOAT64) < ` +
  `${USAGE_NEAR} * SAFE_CAST(${field("ceiling", "[0-9]+")} AS FLOAT64))`;

const since = (interval: string) =>
  `timestamp >= TIMESTAMP_SUB(CURRENT_TIMESTAMP(), INTERVAL ${interval})`;

/**
 * The SQL for whether a line has response times that no event needs. One needs the
 * ten minutes that `unanswered()` takes.
 */
const TIMES = `REGEXP_CONTAINS(textPayload, 'memory-router-usage-time') ` +
  `AND NOT COALESCE(SAFE_CAST(${field("waited", "[0-9]+")} AS INT64) >= ` +
  `${USAGE_MANY_CLIENTS} AND SAFE_CAST(${field("unanswered", "[0-9]+")} AS INT64) > ` +
  `SAFE_CAST(${field("answered", "[0-9]+")} AS INT64), FALSE)`;

/**
 * The SQL for whether a line on a reason is one that no event needs: it refused
 * nothing, or another line of its hour on the same has as many clients.
 */
const FEWER = `REGEXP_CONTAINS(textPayload, 'memory-router-usage-refusals') ` +
  String.raw`AND (NOT REGEXP_CONTAINS(textPayload, r'\boutcome\\?":\\?"refused') ` +
  `OR ROW_NUMBER() OVER (PARTITION BY TO_JSON_STRING(labels), ` +
  ["reason", "group", "outcome", "scope"].map((name) =>
    String.raw`REGEXP_EXTRACT(textPayload, r'\b${name}\\?":\\?"([a-z0-9-]+)'), `
  ).join("") +
  `DIV(SAFE_CAST(${field("from", "[0-9]+")} AS INT64), 3600) ` +
  `ORDER BY SAFE_CAST(${field("clients", "[0-9]+")} AS INT64) DESC) > 1)`;

// The labels come as JSON, because BigQuery replaces characters in the names of
// columns. The first line of each router shows whether it was already running.
export const routerSql = (table: string): string =>
  `SELECT UNIX_MILLIS(timestamp), TO_JSON_STRING(labels), textPayload ` +
  `FROM \`${table}\` WHERE ${since(`${USAGE_HISTORY_DAYS} DAY`)} ` +
  `AND REGEXP_CONTAINS(textPayload, ` +
  `'memory-router-(usage-(hour|ceiling|refusals|times|time-ranges)|client-settings)') ` +
  `QUALIFY ${since(`${ROUTER_USAGE_HOURS} HOUR`)} ` +
  `OR NOT (COALESCE(${QUIET}, FALSE) OR (${TIMES}) OR COALESCE(${FEWER}, FALSE)) ` +
  `OR ROW_NUMBER() OVER (PARTITION BY TO_JSON_STRING(labels) ` +
  `ORDER BY timestamp) = 1 ` +
  `ORDER BY timestamp`;

/** The host that wrote a line, from the line's labels as JSON. */
function hostOf(labels: string): string {
  const host = Object.entries(JSON.parse(labels) as Record<string, unknown>)
    .find(([key]) => key.endsWith("resource_name"))?.[1];
  if (typeof host !== "string" || !/^[a-z0-9-]+-[a-z0-9]+$/.test(host)) {
    throw new Error("a line without its host");
  }
  return host;
}

/**
 * The event in a line. Cloud Logging holds the text of a serial port with a
 * backslash before each quotation mark.
 */
function eventOf(text: string): Record<string, unknown> {
  const line = text.startsWith('{\\"') ? JSON.parse(`"${text}"`) : text;
  return JSON.parse(line);
}

/** The blocks in a line on settings, or undefined from a router that says none. */
function blocksIn(event: Record<string, unknown>): Blocks | undefined {
  const { blocks_held: held, blocks_until: until } = event;
  if (held === undefined && until === undefined) return undefined;
  const count = (value: unknown): value is number =>
    Number.isInteger(value) && Number(value) >= 0 && Number(value) < 1e12;
  if (!count(held) || !Array.isArray(until) || !until.every(count)) {
    throw new Error("blocks without their number or their ends");
  }
  return { held, ends: until.map((end) => end * 1000) };
}

/**
 * The blocks that still hold at `at`. A router lists the ends of the first
 * blocks alone, so once all of these are past, `held` can be too high.
 */
export const blocksAt = ({ held, ends }: Blocks, at: number): Blocks => {
  const left = ends.filter((end) => end > at);
  return { held: held - (ends.length - left.length), ends: left };
};

/**
 * Adds a further part of an hour to the parts before it. The ceiling is that
 * of the last part.
 */
function joined(key: string, one: Usage, other: Usage): Usage {
  const uncounted = one.uncounted + other.uncounted;
  const most = (field: "scopes" | "median" | "p99" | "max" | "past") =>
    Math.max(one[field], other[field]);
  const { ceiling } = other;
  if (ADDS_UP.has(key)) {
    const total = one.max + other.max;
    return {
      scopes: most("scopes"),
      median: total,
      p99: total,
      max: total,
      past: most("past"),
      uncounted,
      ceiling,
    };
  }
  return {
    scopes: most("scopes"),
    median: most("median"),
    p99: most("p99"),
    max: most("max"),
    past: most("past"),
    uncounted,
    ceiling,
  };
}

/** What one router's lines read so far say. */
interface Lines
  extends
    Pick<
      Router,
      "ceilingsPassed" | "settings" | "settingsRead" | "started" | "minutes"
    > {
  hours: Map<number, RouterHour>;
}

/** The settings after a router said `result`, which it may have said before. */
const saying = (
  before: Settings | undefined,
  result: string,
  written: number,
): Settings => ({
  result,
  since: before?.result === result ? before.since : written,
  written,
});

/** How many scopes of one kind used anything, by the numbers of a report. */
export const scopesOf = (
  usage: ReadonlyMap<string, Usage>,
  scope: string,
): number =>
  maxOf([
    0,
    ...[...usage].map(([key, one]) =>
      key.startsWith(usageKey(scope, "")) ? one.scopes : 0
    ),
  ]);

/**
 * The records of one router, from its hourly reports and its lines on tens of
 * minutes, oldest first. Without a report, the lines on response times say how
 * many clients there were. Without those too, the hour before says it.
 */
function recordsOf(
  hours: ReadonlyMap<number, RouterHour>,
  { refusals, times }: Minutes,
): RouterRecord[] {
  const records = new Map<number, RouterRecord>();
  const timed = new Map<RouterRecord, number>();
  for (const report of hours.values()) {
    const { hour, written, usage } = report;
    const had = {
      principal: scopesOf(usage, "principal"),
      address: scopesOf(usage, "address"),
    };
    records.set(hour, { hour, written, report, lines: [], had });
  }
  const recordOf = (from: number, written: number): RouterRecord => {
    const hour = Math.floor(from / HOUR_MS) * HOUR_MS;
    const record: RouterRecord = records.get(hour) ??
      { hour, written, lines: [], had: { principal: 0, address: 0 } };
    records.set(hour, record);
    if (!record.report) {
      record.written = Math.max(record.written, written);
      record.until = Math.max(record.until ?? 0, from + TEN_MINUTES_MS);
    }
    return record;
  };
  for (const { from, written, clients } of times) {
    const record = recordOf(from, written);
    timed.set(record, Math.max(timed.get(record) ?? 0, clients));
  }
  for (const line of [...refusals, ...unanswered(times)]) {
    recordOf(line.from, line.written).lines.push(line);
  }
  const all = [...records.values()].sort((a, b) => a.hour - b.hour);
  all.forEach((record, index) => {
    const { had, lines, report } = record;
    const before = report ? undefined : all[index - 1]?.had;
    const asked = { principal: timed.get(record), address: undefined };
    for (const scope of ["principal", "address"] as const) {
      had[scope] = maxOf([
        had[scope],
        asked[scope] ?? before?.[scope] ?? 0,
        ...lines.filter((line) => line.scope === scope)
          .map(({ clients }) => clients),
      ]);
    }
  });
  return all;
}

/** The reports in `rows` of time written, labels and text, oldest first. */
export function readUsage(rows: readonly string[][]): RouterUsage {
  const routers = new Map<string, Lines>();
  const seen = new Set<string>();
  const damaged: number[] = [];
  // The parts in which each hour was reported: what they counted, and of what.
  const parts = new Map<RouterHour, { covered: number; keys: Set<string> }[]>();
  for (const [at, labels, text] of rows) {
    const written = Number(at);
    try {
      const host = hostOf(labels);
      const event = eventOf(text);
      const router: Lines = routers.get(host) ??
        {
          hours: new Map(),
          ceilingsPassed: [],
          settingsRead: [],
          minutes: noMinutes(),
        };
      // A line that is stored twice counts once. Parts of an hour may come in
      // one moment, and two hourly lines that say the same are one.
      const hourly = event.event === "memory-router-usage-hour";
      const line = JSON.stringify([host, hourly ? "" : at, event]);
      if (seen.has(line)) continue;
      if (event.event === "memory-router-client-settings") {
        const result = textIn(event, "verdict");
        const blocks = blocksIn(event);
        const inForce = event.in_force === true;
        // The first line of a router that starts says one of these. So may the
        // first line in days of a router that is idle.
        if (
          !routers.has(host) &&
          (result === "applied" || (result === "missing" && !inForce))
        ) {
          router.started = written;
        }
        router.settings = saying(router.settings, result, written);
        router.settingsRead.push({
          result,
          file: typeof event.sha256 === "string" ? event.sha256 : "",
          written,
          inForce,
          connections: { ...event.connections ?? {} },
          blocks,
        });
        seen.add(line);
        routers.set(host, router);
        continue;
      }
      if (readMinutes(router.minutes, event, written)) {
        seen.add(line);
        routers.set(host, router);
        continue;
      }
      const hour = numberIn(event, "hour") * 1000;
      if (hour > written + CLOCK_MS) throw new Error("an hour to come");
      const resource = textIn(event, "resource");
      const key = usageKey(textIn(event, "scope"), resource);
      if (event.event === "memory-router-usage-ceiling") {
        router.ceilingsPassed.push({ hour, written, resource });
        seen.add(line);
        routers.set(host, router);
        continue;
      }
      const usage: Usage = {
        scopes: numberIn(event, "scopes"),
        median: numberIn(event, "median"),
        p99: numberIn(event, "p99"),
        max: numberIn(event, "max"),
        past: numberIn(event, "past_ceiling"),
        uncounted: numberIn(event, "uncounted"),
        ceiling: typeof event.ceiling === "number" ? event.ceiling : undefined,
      };
      const covered = numberIn(event, "covered_secs");
      seen.add(line);
      const report: RouterHour = router.hours.get(hour) ??
        { hour, written, covered: 0, usage: new Map() };
      // A part has one line for each scope and resource that was used.
      const known = parts.get(report) ?? [];
      const part = known.find((one) =>
        one.covered === covered && !one.keys.has(key)
      );
      if (part) {
        part.keys.add(key);
      } else {
        parts.set(report, [...known, { covered, keys: new Set([key]) }]);
        report.covered += covered;
      }
      const before = report.usage.get(key);
      report.usage.set(key, before ? joined(key, before, usage) : usage);
      report.written = Math.max(report.written, written);
      if (typeof event.settings === "string") {
        router.settings = saying(router.settings, event.settings, written);
      }
      router.hours.set(hour, report);
      routers.set(host, router);
    } catch {
      damaged.push(written);
    }
  }

  // An instance group names a host after the deployment, with a random ending.
  const deployments = new Map<string, Router[]>();
  for (
    const [name, { hours, ...lines }] of [...routers].sort()
  ) {
    const deployment = name.slice(0, name.lastIndexOf("-"));
    const members = deployments.get(deployment) ?? [];
    members.push({
      ...lines,
      name,
      hours: [...hours.values()].sort((a, b) => a.hour - b.hour),
      records: recordsOf(hours, lines.minutes),
    });
    deployments.set(deployment, members);
  }
  return {
    deployments: [...deployments].sort().map(([name, routers]) => ({
      name,
      routers,
    })),
    damaged,
  };
}

const joinedUsage = (parts: readonly RouterUsage[]): RouterUsage => ({
  deployments: parts.flatMap((usage) => usage.deployments),
  damaged: parts.flatMap((usage) => usage.damaged),
});

/** Reads the reports in every one of `tables`, as they stand at `now`. */
export async function fetchUsage(
  tables: readonly string[],
  env: (key: string) => string | undefined,
  now: number,
): Promise<AllUsage> {
  const rows = await Promise.all(
    tables.map((table) => tableRows(table, routerSql(table), env)),
  );
  const start = now - ROUTER_USAGE_HOURS * HOUR_MS;
  const read = rows.map((lines) =>
    readUsage(lines.filter(([written]) => Number(written) >= start))
  );
  return {
    ...joinedUsage(read),
    history: joinedUsage(rows.map(readUsage)),
    project: tables[0]?.split(".")[0],
    silent: tables.filter((_, index) =>
      read[index].deployments.every(({ routers }) =>
        routers.every(({ hours }) => hours.length === 0)
      )
    ),
  };
}

/** Several routers' reports on one hour, taken together. */
export interface Totals {
  hour: number;

  /** How many seconds the router that counted the least of it counted. */
  covered: number;
  bytesToClients: number;
  bytesFromClients: number;
  requests: number;

  /**
   * The most clients that used any one resource. One that only signed in, or
   * only kept a space open, counts. A client of two routers counts at each.
   */
  clients: number;

  /** The most clients of one router: at least so many are different ones. */
  clientsLeast: number;

  /** What one client received: the highest of the routers' numbers. */
  clientMedian: number;
  clientP99: number;
  clientMax: number;

  /** Keys past a limit on connections, and the most by one of them. */
  keysPastLimit: number;
  connectionsPastLimit: number;

  /** Addresses with a failed sign-in, and the most from one of them. */
  addressesFailing: number;
  signInsFailed: number;

  /** How many clients had a stream that broke, or that a host refused. */
  broken: Count;
  refusedByHost: Count;

  /**
   * The least part of what all clients received that went to one of them, or
   * undefined when nothing was sent.
   */
  busiestShare?: number;
}

/** The clients of the router where the most of them met something. */
export interface Count {
  /** How many met it. Of all routers' clients, it is at least so many. */
  least: number;

  /** How many clients that router had. */
  of: number;

  /** Whether that is the least it can be, because the hour is not reported. */
  partly?: boolean;
}

/** Several routers' reports taken together, as one on `hour`. */
function together(hour: number, reports: readonly RouterHour[]): Totals {
  const all = (scope: string, resource: string, field: "scopes" | "max") =>
    reports.map(({ usage }) =>
      usage.get(usageKey(scope, resource))?.[field] ?? 0
    );
  const sum = (numbers: number[]) => numbers.reduce((a, b) => a + b, 0);
  const received = reports.flatMap(({ usage }) =>
    usage.get(usageKey("principal", "bytes-to-client")) ?? []
  );
  const highest = (numbers: number[]) => maxOf([0, ...numbers]);
  const clients = reports.map(({ usage }) => scopesOf(usage, "principal"));
  // Of two routers with the same number, the one with fewer clients counts.
  const counted = (numbers: number[]): Count => {
    const least = highest(numbers);
    const of = clients.filter((_, index) => numbers[index] === least);
    return { least, of: minOf(of) };
  };
  const bytesToClients = sum(all("everything", "bytes-to-client", "max"));
  const clientMax = highest(received.map((usage) => usage.max));
  return {
    hour,
    covered: minOf(reports.map(({ covered }) => covered)),
    bytesToClients,
    bytesFromClients: sum(all("everything", "bytes-from-client", "max")),
    requests: sum(all("everything", "requests", "max")),
    clients: sum(clients),
    clientsLeast: highest(clients),
    clientMedian: highest(received.map((usage) => usage.median)),
    clientP99: highest(received.map((usage) => usage.p99)),
    clientMax,
    keysPastLimit: sum(all("principal", "connections-past-limit", "scopes")),
    connectionsPastLimit: highest(
      all("principal", "connections-past-limit", "max"),
    ),
    addressesFailing: sum(all("address", "sign-ins-failed", "scopes")),
    signInsFailed: highest(all("address", "sign-ins-failed", "max")),
    broken: counted(all("principal", "broken-streams", "scopes")),
    refusedByHost: counted(
      all("principal", "streams-refused-by-host", "scopes"),
    ),
    busiestShare: bytesToClients > 0
      ? Math.min(1, clientMax / bytesToClients)
      : undefined,
  };
}

/** The hours that `routers` reported, oldest first, taken together. */
export function totals(routers: readonly Router[]): Totals[] {
  const byHour = new Map<number, RouterHour[]>();
  for (const report of routers.flatMap((router) => router.hours)) {
    byHour.set(report.hour, [...byHour.get(report.hour) ?? [], report]);
  }
  return [...byHour].sort(([a], [b]) => a - b)
    .map(([hour, reports]) => together(hour, reports));
}

/**
 * Whether `report` was written before its hour had ended, as a router does when
 * it stops. A router's clock may be a little ahead.
 */
const cutShort = ({ hour, written }: RouterHour) =>
  written < hour + HOUR_MS - CLOCK_MS;

/**
 * What each of `routers` reported of the last hour that any of them did. A router that has not reported that hour yet counts with the hour
 * before it, unless it stopped in that one. An hour that has not ended at `now`
 * counts for a router that has reported no other.
 */
export function lastReports(
  routers: readonly Router[],
  now: number,
): { router: string; report: RouterHour }[] {
  const last = routers.flatMap(({ name, hours }) => {
    const report = hours.findLast(({ hour }) => hour + HOUR_MS <= now) ??
      hours.at(-1);
    return report ? [{ router: name, report }] : [];
  });
  const hour = maxOf([0, ...last.map(({ report }) => report.hour)]);
  return last.filter(({ report }) =>
    report.hour === hour ||
    (report.hour + HOUR_MS === hour && !cutShort(report))
  );
}

/** `lastReports()` taken together, or undefined without a report. */
export function lastHour(
  routers: readonly Router[],
  now: number,
): Totals | undefined {
  const reports = lastReports(routers, now).map(({ report }) => report);
  return reports.length === 0
    ? undefined
    : together(maxOf(reports.map(({ hour }) => hour)), reports);
}

/** What a finding is about, the most urgent first. */
export const FINDING_KINDS = ["past", "near", "fault", "silent"] as const;
export type FindingKind = typeof FINDING_KINDS[number];

/** What each kind of finding makes of the tile's status. */
const FINDING_STATUS: Record<FindingKind, Status> = {
  past: "warn",
  near: "warn",
  fault: "warn",
  silent: "unknown",
};

/** What a finding is about, which says what to do about it. */
export type Topic = "limit" | "connections" | "ai" | "settings" | "reports";

export interface Finding {
  kind: FindingKind;
  topic: Topic;
  what: string;

  /** For AI: the service, and whether its limit refuses calls. */
  service?: string;
  refusing?: boolean;

  /** The router and the hour, for a finding in a report. */
  router?: string;
  hour?: number;
}

/**
 * How bad a finding is. A passed limit did its work, or only reports. Only when
 * an AI limit refuses calls does a service of ours stop for the people using it.
 */
export const findingStatus = ({ kind, topic, refusing }: Finding): Status =>
  kind === "past" && topic === "ai" && refusing ? "bad" : FINDING_STATUS[kind];

/** What one scope of each kind is called, and several. */
const SCOPES: Record<string, { one: string; several: string }> = {
  principal: { one: "client", several: "clients" },
  address: { one: "address", several: "addresses" },
  space: { one: "space", several: "spaces" },
};

const EVERYTHING = "all clients together";

/** What the pages call the resources whose own name does not say it. */
export const RESOURCES: Record<string, string> = {
  "bytes-to-client": "data sent to clients",
  "bytes-from-client": "data received from clients",
  "sign-ins-failed": "failed sign-ins",
  "connections-past-limit": "connections",
};

export const resourceName = (resource: string): string =>
  RESOURCES[resource] ?? resource.replaceAll("-", " ");

/** A finding in one hour. */
export interface HourFinding extends Pick<Finding, "kind" | "topic" | "what"> {
  hour: number;

  /** When the last line that says so was written. */
  written: number;

  /** What tells this finding from the others of its kind and hour. */
  about: string;

  /** Until when it is known, if the router still counts the hour. */
  until?: number;

  /** The same finding in several hours, without its number. */
  always: string;

  /** Its number in this hour. */
  number?: string;
}

/** The finding that everything together passed the limit on `resource`. */
const everythingPassed = (resource: string) => {
  const what = `${EVERYTHING} passed the limit on ${resourceName(resource)}`;
  return {
    kind: "past" as const,
    topic: "limit" as const,
    what,
    about: usageKey("everything", resource),
    always: what,
  };
};

/** What `report` says is past a limit, near one, or not counted. */
function findingsIn(
  report: RouterHour,
): Omit<HourFinding, "hour" | "written">[] {
  const found: Omit<HourFinding, "hour" | "written">[] = [];
  let uncounted = false;
  for (const [key, usage] of report.usage) {
    const [scope, resource] = key.split(" ");
    const names = SCOPES[scope];
    const limit = `the limit on ${resourceName(resource)}`;
    const share = usage.ceiling ? usage.max / usage.ceiling : 0;
    const who = names ? `the busiest ${names.one}` : EVERYTHING;
    uncounted ||= usage.uncounted > 0;
    if (resource === "connections-past-limit" && usage.scopes > 0) {
      const number = `${usage.scopes} ${usage.scopes === 1 ? "key" : "keys"}`;
      found.push({
        kind: "past",
        topic: "connections",
        what: `${number} passed ${limit}`,
        about: key,
        always: `some keys passed ${limit}`,
        number,
      });
    } else if (usage.past > 0 && names) {
      const number = `${usage.past} ${
        usage.past === 1 ? names.one : names.several
      }`;
      found.push({
        kind: "past",
        topic: "limit",
        what: `${number} passed ${limit}`,
        about: key,
        always: `some ${names.several} passed ${limit}`,
        number,
      });
    } else if (usage.past > 0) {
      found.push(everythingPassed(resource));
    } else if (share > 1) {
      // A router compares each part of an hour with the limit by itself.
      const number = `${Math.floor(100 * share)}%`;
      const parts =
        "which did not act because the router counted the hour in parts";
      found.push({
        kind: "past",
        topic: "limit",
        what: `${who} used ${number} of ${limit}, ${parts}`,
        about: `${key} in parts`,
        always: `${who} used more than ${limit}, ${parts},`,
        number,
      });
    } else if (share >= USAGE_NEAR) {
      const number = `${Math.floor(100 * share)}%`;
      found.push({
        kind: "near",
        topic: "limit",
        what: `${who} used ${number} of ${limit}`,
        about: key,
        always: `${who} ${names ? "was" : "were"} near ${limit}`,
        number,
      });
    }
  }
  if (uncounted) {
    const what = "some use was not counted";
    found.push({ kind: "fault", topic: "reports", what, about: "", always: what });
  }
  return found;
}

/**
 * What the lines of `router` say of each hour, oldest first: its reports, and
 * the line it writes at once when everything together passes a limit.
 */
export function hourFindings({ hours, ceilingsPassed }: Router): HourFinding[] {
  const found = new Map<string, HourFinding>();
  const add = (one: HourFinding) => {
    const key = `${one.hour} ${one.kind} ${one.about}`;
    const written = Math.max(one.written, found.get(key)?.written ?? 0);
    found.set(key, { ...one, written });
  };
  for (const report of hours) {
    const { hour, written } = report;
    for (const finding of findingsIn(report)) add({ ...finding, hour, written });
  }
  for (const { hour, written, resource } of ceilingsPassed) {
    add({ ...everythingPassed(resource), hour, written });
  }
  return [...found.values()].sort((a, b) => a.hour - b.hour);
}

/** When `router` last wrote a line. */
export const lastLine = (
  { hours, ceilingsPassed, settingsRead }: Router,
): number =>
  maxOf([
    0,
    ...[hours, ceilingsPassed, settingsRead].map((lines) =>
      lines.at(-1)?.written ?? 0
    ),
  ]);

/** Whether the last line of `router` is the report of a router that stops. */
function stopped(router: Router): boolean {
  const report = router.hours.at(-1);
  return report !== undefined && cutShort(report) &&
    report.written === lastLine(router);
}

/**
 * Whether `router` has been silent for two hours, and another router of its
 * deployment took its place. The other one starts first, so its start may be up
 * to an hour before the last line of `router`.
 */
function replaced(
  router: Router,
  { routers }: Deployment,
  now: number,
): boolean {
  const last = lastLine(router);
  const from = Math.max(last - HOUR_MS, router.started ?? 0);
  return now - last > COUNTS_MS &&
    routers.some(({ started }) => (started ?? 0) > from);
}

/** The settings that one router holds. */
export interface Held {
  router: string;

  /** The digest of the file it last read. */
  file: string;

  /** Its blocks, or nothing when its lines do not say. */
  blocks?: Blocks;
}

/** The routers of one deployment, by whether they still run. */
export interface DeploymentHeld {
  deployment: string;
  held: Held[];

  /**
   * The routers that were silent and seem replaced, and when each last wrote.
   * One that runs but serves nobody looks the same. They are listed for as long
   * as a router's word on its settings counts.
   */
  silent: { router: string; last: number }[];
}

/**
 * What each router that runs at `now` last said of its settings, by deployment.
 * `usage` holds lines for as long as they are kept, because a router writes one
 * only when its settings change.
 */
export const settingsHeld = (
  usage: RouterUsage,
  now: number,
): DeploymentHeld[] =>
  usage.deployments.map((deployment) => {
    const held: Held[] = [];
    const silent: DeploymentHeld["silent"] = [];
    for (const router of deployment.routers) {
      if (stopped(router)) continue;
      const last = lastLine(router);
      if (replaced(router, deployment, now)) {
        if (now - last <= SETTINGS_COUNT_MS) {
          silent.push({ router: router.name, last });
        }
        continue;
      }
      const read = router.settingsRead.at(-1);
      held.push({
        router: router.name,
        file: read?.file ?? "",
        blocks: read?.blocks && blocksAt(read.blocks, now),
      });
    }
    return { deployment: deployment.name, held, silent };
  });

/** Whether a router wrote an hourly report within two hours of `now`. */
export const reportedLately = (usage: RouterUsage, now: number): boolean =>
  usage.deployments.some(({ routers }) =>
    routers.some(({ hours }) =>
      hours.some(({ written }) => now - written <= COUNTS_MS)
    )
  );

/** How much of one hourly limit was used. */
export interface LimitUse {
  deployment: string;

  /** Who used the most: one of the clients, or all of them together. */
  who: string;
  resource: string;
  used: number;
  ceiling: number;
  hour: number;
}

/**
 * The use of each limit in the last hour that a router of each deployment
 * reported within two hours of `now`: that of the router that used the most.
 */
export function limitsNow(usage: RouterUsage, now: number): LimitUse[] {
  const uses = new Map<string, LimitUse>();
  for (const { name, routers } of usage.deployments) {
    for (const { hours } of routers) {
      const last = hours.at(-1);
      if (last === undefined || now - last.written > COUNTS_MS) continue;
      for (const [key, { max, ceiling }] of last.usage) {
        if (!ceiling) continue;
        const [scope, resource] = key.split(" ");
        const before = uses.get(`${name} ${key}`);
        if (before && before.used / before.ceiling >= max / ceiling) continue;
        uses.set(`${name} ${key}`, {
          deployment: name,
          who: SCOPES[scope] ? `the busiest ${SCOPES[scope].one}` : EVERYTHING,
          resource,
          used: max,
          ceiling,
          hour: last.hour,
        });
      }
    }
  }
  return [...uses.values()];
}

/**
 * What is wrong with the settings file of `router`, or undefined. What the
 * router last said counts until it says something else, or for two days. A file
 * may be missing for an hour, as it is after a start.
 *
 * A router that is gone says nothing else. So after two hours its word counts
 * no longer if the last thing it wrote is the report of a router that stops, or
 * if a router of its `deployment` started later and took the file.
 */
function settingsFault(
  { hours, settings }: Router,
  deployment: Deployment,
  now: number,
): string | undefined {
  if (settings === undefined || settings.result === "applied") return undefined;
  const { result, since, written } = settings;
  if (now - written > SETTINGS_COUNT_MS) return undefined;
  if (result === "missing" && now - since < HOUR_MS) return undefined;
  const last = hours.at(-1);
  const stopped = last && cutShort(last) && written <= last.written;
  const replaced = deployment.routers.some((other) =>
    other.settings?.result === "applied" && (other.started ?? 0) > since
  );
  if (now - written > COUNTS_MS && (stopped || replaced)) return undefined;
  return `the settings file is ${result}`;
}

/**
 * What in `usage` is past a limit or near one, and what makes the reports
 * incomplete. A line counts for two hours after it was written, but for what
 * `settingsFault` says of a settings file.
 */
export function findings(usage: RecentUsage, now: number): Finding[] {
  const counts = (written: number) => now - written <= COUNTS_MS;
  const found = new Map<string, Finding>();
  const add = (finding: Finding) => {
    const { router, hour, what } = finding;
    found.set(JSON.stringify([router, hour, what]), finding);
  };
  const members = usage.deployments.flatMap((deployment) =>
    deployment.routers.map((router) => ({ deployment, router }))
  );
  for (const { deployment, router } of members) {
    for (const { kind, topic, what, hour, written } of hourFindings(router)) {
      if (counts(written)) {
        add({ kind, topic, what, router: router.name, hour });
      }
    }
    const what = settingsFault(router, deployment, now);
    if (what !== undefined) {
      add({ kind: "fault", topic: "settings", what, router: router.name });
    }
  }
  const damaged = usage.damaged.filter(counts).length;
  if (damaged > 0) {
    const what = `damaged lines in the last two hours: ${damaged}`;
    add({ kind: "fault", topic: "reports", what });
  }
  for (const table of usage.silent) {
    const what = `no report in ${ROUTER_USAGE_HOURS} hours in ${table}`;
    add({ kind: "silent", topic: "reports", what });
  }
  return [...found.values()].sort((a, b) =>
    FINDING_KINDS.indexOf(a.kind) - FINDING_KINDS.indexOf(b.kind)
  );
}

/**
 * When the last report was written, or undefined without one. Of several
 * deployments, the one that has been without a report for longest counts.
 */
export function lastWritten(usage: RouterUsage): number | undefined {
  const written = usage.deployments.flatMap(({ routers }) => {
    const times = routers.flatMap(({ hours }) =>
      hours.map((hour) => hour.written)
    );
    return times.length ? [maxOf(times)] : [];
  });
  return written.length ? minOf(written) : undefined;
}

/** `bytes` with a unit, such as `3.1 GB`. */
export function humanBytes(bytes: number): string {
  const units = ["B", "kB", "MB", "GB", "TB", "PB"];
  let unit = 0;
  let value = bytes;
  while (value >= 999.5 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = unit === 0 || value >= 99.5 ? 0 : 1;
  return `${value.toFixed(digits)} ${units[unit]}`;
}
