/**
 * Reads the hourly usage reports of the Memory routers, which the router
 * usage tile and its page draw.
 *
 * A router writes a report line for each kind of scope (everything together,
 * principals, addresses, spaces) and resource when an hour has ended, and a
 * line at once when everything together passes a ceiling. Cloud Logging copies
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

import { maxOf } from "@commonfabric/collections/math";

import { ROUTER_USAGE_HOURS, ROUTER_USAGE_NEAR } from "./config.ts";
import { bigQuery } from "./gcp.ts";
import type { Status } from "./types.ts";

const HOUR_MS = 3_600_000;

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

  /** What last came of the router's settings file, if it has one. */
  settings?: string;

  /** By scope and resource, as `usageKey` joins them. */
  usage: Map<string, Usage>;
}

/** One router's reports, oldest hour first. */
export interface Router {
  name: string;
  hours: RouterHour[];

  /** The hours in which everything together passed a ceiling. */
  ceilingsPassed: Set<number>;
}

/** The routers of one deployment, by name. */
export interface Deployment {
  name: string;
  routers: Router[];
}

export interface RouterUsage {
  deployments: Deployment[];

  /** How many lines were damaged on the way, and left out. */
  damaged: number;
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

// Newest first, so that a response cut off at BigQuery's size limit lacks the
// oldest hours. The labels come as JSON, because BigQuery replaces characters
// in the names of columns.
const sqlFor = (table: string) =>
  `SELECT UNIX_MILLIS(timestamp), TO_JSON_STRING(labels), textPayload ` +
  `FROM \`${table}\` WHERE timestamp >= ` +
  `TIMESTAMP_SUB(CURRENT_TIMESTAMP(), INTERVAL ${ROUTER_USAGE_HOURS} HOUR) ` +
  `AND STRPOS(textPayload, 'memory-router-usage-') > 0 ` +
  `ORDER BY timestamp DESC`;

/** The rows of `table`: none while Cloud Logging has not made it yet. */
async function rowsOf(
  table: string,
  env: (key: string) => string | undefined,
): Promise<string[][]> {
  try {
    return await bigQuery(table.split(".")[0], sqlFor(table), env);
  } catch (error) {
    if (error instanceof Error && error.message.endsWith("HTTP 404")) return [];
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

/** Adds a further part of an hour to the parts before it. */
function joined(key: string, one: Usage, other: Usage): Usage {
  const uncounted = one.uncounted + other.uncounted;
  const most = (field: "scopes" | "median" | "p99" | "max" | "past") =>
    Math.max(one[field], other[field]);
  const ceiling = other.ceiling ?? one.ceiling;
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

/** The reports in `rows` of time written, labels and text. */
export function readUsage(rows: readonly string[][]): RouterUsage {
  const routers = new Map<
    string,
    { hours: Map<number, RouterHour>; ceilingsPassed: Set<number> }
  >();
  const seen = new Set<string>();
  let damaged = 0;
  // Oldest first, so that the last part of an hour says how the settings are.
  for (const [at, labels, text] of rows.toReversed()) {
    try {
      const host = hostOf(labels);
      const event = eventOf(text);
      const hour = numberIn(event, "hour") * 1000;
      const written = Number(at);
      const key = usageKey(textIn(event, "scope"), textIn(event, "resource"));
      const router = routers.get(host) ??
        { hours: new Map(), ceilingsPassed: new Set() };
      if (event.event === "memory-router-usage-ceiling") {
        router.ceilingsPassed.add(hour);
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
      // A line that is stored twice counts once.
      const line = `${host} ${JSON.stringify(event)}`;
      if (seen.has(line)) continue;
      seen.add(line);
      const report = router.hours.get(hour) ??
        { hour, written, usage: new Map() };
      const before = report.usage.get(key);
      report.usage.set(key, before ? joined(key, before, usage) : usage);
      report.written = Math.max(report.written, written);
      if (typeof event.settings === "string") report.settings = event.settings;
      router.hours.set(hour, report);
      routers.set(host, router);
    } catch {
      damaged++;
    }
  }

  // An instance group names a host after the deployment, with a random ending.
  const deployments = new Map<string, Router[]>();
  for (const [name, { hours, ceilingsPassed }] of [...routers].sort()) {
    const deployment = name.slice(0, name.lastIndexOf("-"));
    const members = deployments.get(deployment) ?? [];
    members.push({
      name,
      hours: [...hours.values()].sort((a, b) => a.hour - b.hour),
      ceilingsPassed,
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
): Promise<RouterUsage> {
  const rows = await Promise.all(tables.map((table) => rowsOf(table, env)));
  const read = rows.map(readUsage);
  return {
    deployments: read.flatMap((usage) => usage.deployments),
    damaged: read.reduce((sum, usage) => sum + usage.damaged, 0),
  };
}

/** Several routers' reports on one hour, taken together. */
export interface Totals {
  hour: number;
  bytesToClients: number;
  bytesFromClients: number;
  requests: number;

  /** A client of two routers counts at each. */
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

/** The hours that `routers` reported, oldest first, taken together. */
export function totals(routers: readonly Router[]): Totals[] {
  const byHour = new Map<number, RouterHour[]>();
  for (const report of routers.flatMap((router) => router.hours)) {
    byHour.set(report.hour, [...byHour.get(report.hour) ?? [], report]);
  }
  return [...byHour].sort(([a], [b]) => a - b).map(([hour, reports]) => {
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
      bytesToClients: sum(all("everything", "bytes-to-client", "max")),
      bytesFromClients: sum(all("everything", "bytes-from-client", "max")),
      requests: sum(all("everything", "requests", "max")),
      clients: sum(reports.map(({ usage }) =>
        highest(
          ["bytes-to-client", "bytes-from-client", "requests"].map((resource) =>
            usage.get(usageKey("principal", resource))?.scopes ?? 0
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
  });
}

/** Something past a limit, or near one. */
export interface Finding {
  router: string;
  hour: number;
  status: Status;
  what: string;
}

/**
 * What each router's last report says is past a limit, or near one, and which
 * routers passed a ceiling in the present hour. A report counts for two hours
 * after it was written: a router that is idle afterwards writes no newer one.
 */
export function findings(usage: RouterUsage, now: number): Finding[] {
  const found: Finding[] = [];
  const present = Math.floor(now / HOUR_MS) * HOUR_MS;
  for (const router of usage.deployments.flatMap((one) => one.routers)) {
    const add = (hour: number, status: Status, what: string) =>
      found.push({ router: router.name, hour, status, what });
    if (router.ceilingsPassed.has(present)) {
      add(present, "bad", "all clients together passed a ceiling");
    }
    const last = router.hours.at(-1);
    if (!last || now - last.written > 2 * HOUR_MS) continue;
    for (const [key, { scopes, max, past, ceiling }] of last.usage) {
      const [scope, resource] = key.split(" ");
      if (resource === "connections-past-limit" && scopes > 0) {
        add(last.hour, "bad", `${scopes} past the limit on connections`);
      } else if (past > 0) {
        const who = scope === "everything"
          ? "all clients together"
          : `${past} of scope ${scope}`;
        add(last.hour, "bad", `${who} passed the ceiling on ${resource}`);
      } else if (
        scope === "principal" && ceiling && max >= ROUTER_USAGE_NEAR * ceiling
      ) {
        const share = Math.floor(100 * max / ceiling);
        add(
          last.hour,
          "warn",
          `the busiest client is at ${share}% of the ceiling on ${resource}`,
        );
      }
    }
  }
  return found;
}

/** When the newest report was written, or undefined without one. */
export function lastWritten(usage: RouterUsage): number | undefined {
  const written = usage.deployments.flatMap(({ routers }) =>
    routers.flatMap(({ hours }) => hours.map((hour) => hour.written))
  );
  return written.length ? maxOf(written) : undefined;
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
  return `${unit === 0 || value >= 99.5 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}
