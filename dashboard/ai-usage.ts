/**
 * Reads what the AI gateway's token counter logs: the tokens of each service
 * and of all services together in each day (UTC), and the daily ceilings.
 *
 * The counter holds its totals in memory. It logs the totals so far with the
 * first call that ends in each ten minutes, a line at once when a total reaches
 * its ceiling, and the final totals when a day or the counter ends. Cloud
 * Logging copies those lines to a BigQuery table. A line names services, and no
 * person. The infra repository's `tofu/core-budget/README.md` says more.
 *
 * A run is the time from one start of the counter to the next. Each run counts
 * from zero, so a day's tokens are those of every run in it. A ceiling is
 * compared with the tokens of one run.
 */

import { USAGE_HISTORY_DAYS, USAGE_NEAR } from "./config.ts";
import { bigQuery, BigQueryError } from "./gcp.ts";

export const DAY_MS = 86_400_000;

/** The names that the counter gives to totals of more than one service. */
export const EVERYTHING = "(everything)";
export const UNLISTED = "(unlisted)";

const STARTING = "starting";
const REACHED = "AI token ceiling reached";
const SO_FAR = "AI tokens so far";
const SERVICE_TOTAL = "AI tokens of a service";
const WHOLE_TOTAL = "AI tokens of every service";
const MESSAGES = [STARTING, REACHED, SO_FAR, SERVICE_TOTAL, WHOLE_TOTAL];

/** One service's use in one day of one run, as last logged. */
export interface AiTotal {
  service: string;
  tokens: number;

  /** How many calls the service's ceiling refused. */
  refused: number;

  /** The daily ceiling, once the counter has logged it. */
  ceiling?: number;

  /** Whether the ceiling refuses calls, or only reports. */
  refusing?: boolean;
}

/** What one run of the counter logged of one day. */
export interface AiRunDay {
  /** When the day ends, in milliseconds. */
  ends: number;

  /** The number of the run, counted from the oldest line read. */
  run: number;

  /** When the last of these totals was written. */
  written: number;

  /** Whether the totals are the final ones. */
  final: boolean;

  /** How many of the counter's log lines were lost before the final totals. */
  lostLines: number;
  totals: Map<string, AiTotal>;
}

/** A moment at which a total came near its ceiling, or reached it. */
export interface AiCeiling {
  kind: "near" | "reached";
  at: number;
  ends: number;
  service: string;
  tokens: number;
  ceiling: number;
  refusing: boolean;
}

export interface AiUsage {
  /** Oldest first. */
  days: AiRunDay[];
  ceilings: AiCeiling[];

  /** When each run started that began after the oldest line read. */
  starts: { run: number; at: number }[];

  /** When each line was written that could not be read. */
  damaged: number[];
}

const TABLE = /^[A-Za-z0-9-]+(\.[A-Za-z0-9_]+){2}$/;

/**
 * The query for the counter's lines. Of the totals so far it returns, for each
 * run, day and service, the last line and the first one near the ceiling.
 */
export const aiSql = (table: string): string =>
  `WITH lines AS (SELECT timestamp, TO_JSON_STRING(jsonPayload) AS line ` +
  `FROM \`${table}\` WHERE timestamp >= TIMESTAMP_SUB(CURRENT_TIMESTAMP(), ` +
  `INTERVAL ${USAGE_HISTORY_DAYS} DAY)), ` +
  `named AS (SELECT timestamp, line, JSON_VALUE(line, '$.message') AS message, ` +
  `JSON_VALUE(line, '$.service') AS service, ` +
  `JSON_VALUE(line, '$.period_ends') AS ends, ` +
  `COALESCE(SAFE_CAST(JSON_VALUE(line, '$.tokens') AS FLOAT64) >= ` +
  `${USAGE_NEAR} * SAFE_CAST(JSON_VALUE(line, '$.ceiling') AS FLOAT64), FALSE) ` +
  `AS near FROM lines), ` +
  `runs AS (SELECT *, COUNTIF(message = '${STARTING}') ` +
  `OVER (ORDER BY timestamp) AS run FROM named ` +
  `WHERE message IN (${MESSAGES.map((message) => `'${message}'`).join(", ")})) ` +
  `SELECT UNIX_MILLIS(timestamp), run, line FROM runs WHERE TRUE ` +
  `QUALIFY message != '${SO_FAR}' ` +
  `OR ROW_NUMBER() OVER (PARTITION BY run, message, ends, service ` +
  `ORDER BY timestamp DESC) = 1 ` +
  `OR (near AND ROW_NUMBER() OVER (PARTITION BY run, message, ends, service, ` +
  `near ORDER BY timestamp) = 1) ` +
  `ORDER BY timestamp`;

/** A whole number, which BigQuery may hold as `5.0` or as text. */
function numberIn(line: Record<string, unknown>, field: string): number {
  const value = line[field];
  const number = typeof value === "string" && value !== ""
    ? Number(value)
    : value;
  if (typeof number !== "number" || !Number.isFinite(number) || number < 0) {
    throw new Error(`a line without ${field}`);
  }
  return number;
}

function serviceIn(line: Record<string, unknown>): string {
  if (typeof line.service !== "string") throw new Error("a line of no service");
  return line.service;
}

/** The usage in `rows` of time written, run and line, oldest first. */
export function readAiUsage(rows: readonly string[][]): AiUsage {
  const usage: AiUsage = { days: [], ceilings: [], starts: [], damaged: [] };
  const days = new Map<string, AiRunDay>();
  for (const [at, runText, text] of rows) {
    const written = Number(at);
    const run = Number(runText);
    try {
      const line: Record<string, unknown> = JSON.parse(text);
      if (line.message === STARTING) {
        usage.starts.push({ run, at: written });
        continue;
      }
      const tokens = numberIn(line, "tokens");
      if (line.message === REACHED) {
        usage.ceilings.push({
          kind: "reached",
          at: written,
          ends: (Math.floor(written / DAY_MS) + 1) * DAY_MS,
          service: serviceIn(line),
          tokens,
          ceiling: numberIn(line, "ceiling"),
          refusing: line.refusing === true,
        });
        continue;
      }
      const ends = numberIn(line, "period_ends") * 1000;
      const refused = numberIn(line, "refused");
      const whole = line.message === WHOLE_TOTAL;
      const service = whole ? EVERYTHING : serviceIn(line);
      const lostLines = whole ? numberIn(line, "dropped_lines") : 0;
      const key = `${run} ${ends}`;
      const day = days.get(key) ??
        { ends, run, written, final: false, lostLines, totals: new Map() };
      const total: AiTotal = { ...day.totals.get(service), service, tokens, refused };
      if (line.message === SO_FAR) {
        const ceiling = numberIn(line, "ceiling");
        const refusing = line.refusing === true;
        Object.assign(total, { ceiling, refusing });
        const known = usage.ceilings.some((one) =>
          one.kind === "near" && one.ends === ends && one.service === service &&
          one.at >= (usage.starts.at(-1)?.at ?? 0)
        );
        if (tokens >= USAGE_NEAR * ceiling && tokens < ceiling && !known) {
          usage.ceilings.push({
            kind: "near",
            at: written,
            ends,
            service,
            tokens,
            ceiling,
            refusing,
          });
        }
      } else {
        day.final = true;
      }
      day.totals.set(service, total);
      day.written = written;
      day.lostLines = Math.max(day.lostLines, lostLines);
      days.set(key, day);
    } catch {
      usage.damaged.push(written);
    }
  }
  usage.days = [...days.values()];
  return usage;
}

/** The table that `raw` names, or undefined. It goes into a query. */
export function aiUsageTable(raw: string | undefined): string | undefined {
  const table = raw?.trim();
  if (!table) return undefined;
  if (!TABLE.test(table)) {
    throw new Error("AI_USAGE_TABLE holds a name that is no table");
  }
  return table;
}

/** Reads `table`, which has no line while Cloud Logging has not made it yet. */
export async function fetchAiUsage(
  table: string,
  env: (key: string) => string | undefined,
): Promise<AiUsage> {
  try {
    return readAiUsage(await bigQuery(table.split(".")[0], aiSql(table), env));
  } catch (error) {
    if (error instanceof BigQueryError && error.status === 404) {
      return readAiUsage([]);
    }
    throw error;
  }
}

/** What every run of the counter counted in one day. */
export interface AiDay {
  ends: number;
  runs: AiRunDay[];

  /** The tokens of each service in all runs together. */
  tokens: Map<string, number>;
}

/** The days of `usage`, oldest first. */
export function aiDays(usage: AiUsage): AiDay[] {
  const days = new Map<number, AiDay>();
  for (const run of usage.days) {
    const day: AiDay = days.get(run.ends) ??
      { ends: run.ends, runs: [], tokens: new Map() };
    day.runs.push(run);
    for (const { service, tokens } of run.totals.values()) {
      day.tokens.set(service, (day.tokens.get(service) ?? 0) + tokens);
    }
    days.set(run.ends, day);
  }
  return [...days.values()].sort((a, b) => a.ends - b.ends);
}

/** How the day that holds `now` stands. */
export interface AiToday {
  ends: number;

  /** The totals that the ceilings are compared with: those of this run. */
  totals: AiTotal[];

  /** When they were written, or undefined while the counter gave none. */
  written?: number;

  /** What earlier runs counted today. */
  before: number;

  /** When the counter last started, if that was today. */
  restarted?: number;
}

export function aiToday(usage: AiUsage, now: number): AiToday {
  const ends = (Math.floor(now / DAY_MS) + 1) * DAY_MS;
  const start = usage.starts.at(-1);
  const run = start?.run ?? 0;
  const today = usage.days.filter((day) => day.ends === ends);
  const current = today.find((day) => day.run === run);
  const totals = [...current?.totals.values() ?? []];
  const before = today.filter((day) => day !== current)
    .reduce((sum, day) => sum + (day.totals.get(EVERYTHING)?.tokens ?? 0), 0);
  return {
    ends,
    totals: totals.sort((a, b) => b.tokens - a.tokens),
    written: current?.written,
    before,
    restarted: start && start.at >= ends - DAY_MS ? start.at : undefined,
  };
}

/** What a page calls `service`. */
export const serviceName = (service: string): string =>
  service === EVERYTHING
    ? "all services together"
    : service === UNLISTED
    ? "services without a limit of their own"
    : service;
