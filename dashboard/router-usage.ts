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
 * defines the fields.
 *
 * A router writes an hour's report when the next use arrives, so an idle one
 * reports its last hour late. One that restarts reports an hour in parts. The
 * bytes and requests of everything together add up over the parts. For any
 * other number the highest part stands for the hour, as in that repository's
 * `memory-router/scripts/usage_report.py`.
 */

import { maxOf, minOf } from "@commonfabric/collections/math";

import { ROUTER_USAGE_HOURS, ROUTER_USAGE_NEAR } from "./config.ts";
import { bigQuery, BigQueryError } from "./gcp.ts";
import type { Status } from "./types.ts";

const HOUR_MS = 3_600_000;

/**
 * How long a line counts after it was written. A router that is idle, or that
 * was replaced, writes no newer one.
 */
const COUNTS_MS = 2 * HOUR_MS;

/**
 * How long a router's word on its settings file counts. It ends a day before
 * the lines are too old to be read, because older lines say when a router
 * started.
 */
const SETTINGS_COUNT_MS = (ROUTER_USAGE_HOURS - 24) * HOUR_MS;

/** The least that a router counts of an hour it ran in from start to end. */
export const WHOLE_HOUR_SECS = 3599;

/** How far a router's clock may be ahead of the time a line was written. */
const CLOCK_MS = 60_000;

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

/** One router's reports, oldest hour first. */
export interface Router {
  name: string;
  hours: RouterHour[];

  /** Each time everything together passed a ceiling. */
  ceilingsPassed: { hour: number; written: number; resource: string }[];

  /** What last came of the router's settings file, if it has one. */
  settings?: Settings;

  /** When the router started, if its first line shows a start. */
  started?: number;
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

/** The reports of every table. */
export interface AllUsage extends RouterUsage {
  /** The tables that hold no hourly report. */
  silent: string[];
}

export const usageKey = (scope: string, resource: string): string =>
  `${scope} ${resource}`;

/** Whether the parts of an hour add up to the whole. */
const ADDS_UP = new Set([
  usageKey("everything", "bytes-from-client"),
  usageKey("everything", "bytes-to-client"),
  usageKey("everything", "requests"),
]);

const TABLE = /^[A-Za-z0-9-]+(\.[A-Za-z0-9_]+){2}$/;

/**
 * The tables in `raw`, which holds `project.dataset.table` names separated by
 * commas. Throws on a name of another shape, since each goes into a query.
 */
export function usageTables(raw: string | undefined): string[] {
  const tables = (raw ?? "").split(",").map((name) => name.trim())
    .filter(Boolean);
  for (const table of tables) {
    if (!TABLE.test(table)) {
      throw new Error("ROUTER_USAGE_TABLES holds a name that is no table");
    }
  }
  return tables;
}

// The labels come as JSON, because BigQuery replaces characters in the names of
// columns.
const sqlFor = (table: string) =>
  `SELECT UNIX_MILLIS(timestamp), TO_JSON_STRING(labels), textPayload ` +
  `FROM \`${table}\` WHERE timestamp >= ` +
  `TIMESTAMP_SUB(CURRENT_TIMESTAMP(), INTERVAL ${ROUTER_USAGE_HOURS} HOUR) ` +
  `AND REGEXP_CONTAINS(textPayload, ` +
  `'memory-router-(usage|client-settings)') ` +
  `ORDER BY timestamp`;

/** The rows of `table`: none while Cloud Logging has not made it yet. */
async function rowsOf(
  table: string,
  env: (key: string) => string | undefined,
): Promise<string[][]> {
  try {
    return await bigQuery(table.split(".")[0], sqlFor(table), env);
  } catch (error) {
    if (error instanceof BigQueryError && error.status === 404) return [];
    throw error;
  }
}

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

function numberIn(event: Record<string, unknown>, field: string): number {
  const value = event[field];
  if (typeof value !== "number" || !Number.isFinite(value) || value < 0) {
    throw new Error(`a report without ${field}`);
  }
  return value;
}

function textIn(event: Record<string, unknown>, field: string): string {
  const value = event[field];
  if (typeof value !== "string") throw new Error(`a report without ${field}`);
  return value;
}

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
  extends Pick<Router, "ceilingsPassed" | "settings" | "started"> {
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
        { hours: new Map(), ceilingsPassed: [] };
      if (event.event === "memory-router-client-settings") {
        const result = textIn(event, "verdict");
        // The first line of a router that starts says one of these. So may the
        // first line in days of a router that is idle.
        if (
          !routers.has(host) && (result === "applied" || result === "missing")
        ) {
          router.started = written;
        }
        router.settings = saying(router.settings, result, written);
        routers.set(host, router);
        continue;
      }
      const hour = numberIn(event, "hour") * 1000;
      if (hour > written + CLOCK_MS) throw new Error("an hour to come");
      const resource = textIn(event, "resource");
      const key = usageKey(textIn(event, "scope"), resource);
      if (event.event === "memory-router-usage-ceiling") {
        router.ceilingsPassed.push({ hour, written, resource });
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
      // A line that is stored twice counts once.
      const line = `${host} ${JSON.stringify(event)}`;
      if (seen.has(line)) continue;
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

/** Reads the reports in every one of `tables`. */
export async function fetchUsage(
  tables: readonly string[],
  env: (key: string) => string | undefined,
): Promise<AllUsage> {
  const rows = await Promise.all(tables.map((table) => rowsOf(table, env)));
  const read = rows.map(readUsage);
  return {
    deployments: read.flatMap((usage) => usage.deployments),
    damaged: read.flatMap((usage) => usage.damaged),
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
  return {
    hour,
    covered: minOf(reports.map(({ covered }) => covered)),
    bytesToClients: sum(all("everything", "bytes-to-client", "max")),
    bytesFromClients: sum(all("everything", "bytes-from-client", "max")),
    requests: sum(all("everything", "requests", "max")),
    clients: sum(reports.map(({ usage }) =>
      highest(
        [...usage].map(([key, { scopes }]) =>
          key.startsWith(usageKey("principal", "")) ? scopes : 0
        ),
      )
    )),
    clientMedian: highest(received.map((usage) => usage.median)),
    clientP99: highest(received.map((usage) => usage.p99)),
    clientMax: highest(received.map((usage) => usage.max)),
    keysPastLimit: sum(all("principal", "connections-past-limit", "scopes")),
    connectionsPastLimit: highest(
      all("principal", "connections-past-limit", "max"),
    ),
    addressesFailing: sum(all("address", "sign-ins-failed", "scopes")),
    signInsFailed: highest(all("address", "sign-ins-failed", "max")),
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
 * The last hour that `routers` reported, taken together, or undefined without
 * one. A router that has not reported that hour yet counts with the hour
 * before it, unless it stopped in that one. An hour that has not ended at `now`
 * counts for a router that has reported no other.
 */
export function lastHour(
  routers: readonly Router[],
  now: number,
): Totals | undefined {
  const last = routers.flatMap(({ hours }) =>
    hours.findLast(({ hour }) => hour + HOUR_MS <= now) ?? hours.at(-1) ?? []
  );
  if (last.length === 0) return undefined;
  const hour = maxOf(last.map((report) => report.hour));
  return together(
    hour,
    last.filter((one) =>
      one.hour === hour || (one.hour + HOUR_MS === hour && !cutShort(one))
    ),
  );
}

/** What a finding is about, the most urgent first. */
export const FINDING_KINDS = ["past", "near", "fault", "silent"] as const;
export type FindingKind = typeof FINDING_KINDS[number];

/** What each kind of finding makes of the tile's status. */
export const FINDING_STATUS: Record<FindingKind, Status> = {
  past: "bad",
  near: "warn",
  fault: "warn",
  silent: "unknown",
};

export interface Finding {
  kind: FindingKind;
  what: string;

  /** The router and the hour, for a finding in a report. */
  router?: string;
  hour?: number;
}

/** What one scope of each kind is called, and several. */
const SCOPES: Record<string, { one: string; several: string }> = {
  principal: { one: "client", several: "clients" },
  address: { one: "address", several: "addresses" },
  space: { one: "space", several: "spaces" },
};

const EVERYTHING = "all clients together";

/** What `report` says is past a limit, near one, or not counted. */
function findingsIn(report: RouterHour): Pick<Finding, "kind" | "what">[] {
  const found: Pick<Finding, "kind" | "what">[] = [];
  let uncounted = false;
  for (const [key, usage] of report.usage) {
    const [scope, resource] = key.split(" ");
    const names = SCOPES[scope];
    uncounted ||= usage.uncounted > 0;
    if (resource === "connections-past-limit" && usage.scopes > 0) {
      const what = `${usage.scopes} past the limit on connections`;
      found.push({ kind: "past", what });
    } else if (usage.past > 0) {
      const who = names
        ? `${usage.past} ${usage.past === 1 ? names.one : names.several}`
        : EVERYTHING;
      const what = `${who} passed the ceiling on ${resource}`;
      found.push({ kind: "past", what });
    } else if (
      usage.ceiling && usage.max >= ROUTER_USAGE_NEAR * usage.ceiling
    ) {
      const share = Math.floor(100 * usage.max / usage.ceiling);
      const who = names ? `the busiest ${names.one}` : EVERYTHING;
      const what = `${who} at ${share}% of the ceiling on ${resource}`;
      found.push({ kind: "near", what });
    }
  }
  if (uncounted) {
    found.push({ kind: "fault", what: "some use was not counted" });
  }
  return found;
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
export function findings(usage: AllUsage, now: number): Finding[] {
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
    for (const { hour, written, resource } of router.ceilingsPassed) {
      const what = `${EVERYTHING} passed the ceiling on ${resource}`;
      if (counts(written)) {
        add({ kind: "past", what, router: router.name, hour });
      }
    }
    const recent = router.hours.filter(({ written }) => counts(written));
    for (const report of recent) {
      for (const finding of findingsIn(report)) {
        add({ ...finding, router: router.name, hour: report.hour });
      }
    }
    const what = settingsFault(router, deployment, now);
    if (what !== undefined) add({ kind: "fault", what, router: router.name });
  }
  const damaged = usage.damaged.filter(counts).length;
  if (damaged > 0) {
    const what = `damaged lines in the last two hours: ${damaged}`;
    add({ kind: "fault", what });
  }
  for (const table of usage.silent) {
    const what = `no report in ${ROUTER_USAGE_HOURS} hours in ${table}`;
    add({ kind: "silent", what });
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
