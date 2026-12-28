/** Compares the work of each measured action with the limits in the repository. */

/** One action's work, summed over every request and socket it involves. */
export interface Work {
  /** Rows that SQLite returned to the server. */
  rowsRead: number;

  /** Relation rows that the server decoded. */
  rowsDecoded: number;

  /** SQLite virtual machine instructions in read statements. */
  steps: number;

  /** Database transactions that committed. */
  transactions: number;

  /** File syncs that SQLite requested. */
  syncs: number;

  /** Messages in both directions on the sockets of the measured people. */
  messages: number;

  /** Payload bytes of those messages. */
  bytes: number;
}

/** Work or limits by action name. */
export type Actions = Record<string, Work>;

/** The percentage by which bytes can differ from their limit. */
const bytesMargin = 2;

/** The percentage by which each of these counts can exceed its limit. */
const margins: Partial<Record<keyof Work, number>> = {
  rowsRead: 10,
  rowsDecoded: 10,
  steps: 10,
  bytes: bytesMargin,
};

const counters = [
  "rowsRead",
  "rowsDecoded",
  "steps",
  "transactions",
  "syncs",
  "messages",
  "bytes",
] as const satisfies readonly (keyof Work)[];

/** One line of the server's work log, in the fields that have a limit. */
type LogLine = {
  request: string;
  writer: LogCounts;
} & LogCounts;

type LogCounts = {
  rows_read: number;
  rows_decoded: number;
  read_steps: number;
  transactions?: number;
  syncs?: number;
};

/** Parses the server's work log, which holds one JSON line for each request. */
export function parseLog(text: string): LogLine[] {
  return text.split("\n").filter(Boolean).map((line) => JSON.parse(line));
}

/** Adds up what both database connections did for `lines`. */
export function databaseWork(
  lines: LogLine[],
): Omit<Work, "messages" | "bytes"> {
  const total = {
    rowsRead: 0,
    rowsDecoded: 0,
    steps: 0,
    transactions: 0,
    syncs: 0,
  };
  for (const line of lines) {
    for (const counts of [line, line.writer]) {
      for (
        const value of [
          counts.rows_read,
          counts.rows_decoded,
          counts.read_steps,
        ]
      ) {
        if (!Number.isSafeInteger(value)) {
          throw new Error("Missing counter in work log");
        }
      }
      total.rowsRead += counts.rows_read;
      total.rowsDecoded += counts.rows_decoded;
      total.steps += counts.read_steps;
    }
    for (const name of ["transactions", "syncs"] as const) {
      const value = line.writer[name];
      if (value === undefined || !Number.isSafeInteger(value)) {
        throw new Error(`Missing ${name} in work log`);
      }
      total[name] += value;
    }
  }
  return total;
}

/**
 * Returns the highest count that `limit` allows. SQLite adds one sync to a
 * transaction that restarts the write-ahead log. That depends on when a
 * background checkpoint finishes, so each transaction can have one more sync.
 */
function most(counter: keyof Work, limit: Work): number {
  if (counter === "syncs") return limit.syncs + limit.transactions;
  return limit[counter] * (100 + (margins[counter] ?? 0)) / 100;
}

/**
 * Lists each count above its limit, each action without a limit and each
 * limit without an action. `lower` lists the counts below their limit, which
 * do not fail.
 */
export function check(measured: Actions, limits: Actions) {
  const failures: string[] = [];
  const lower: string[] = [];
  for (const [action, work] of Object.entries(measured)) {
    const limit = limits[action];
    if (!limit) {
      failures.push(action + ": no limit recorded");
      continue;
    }
    for (const counter of counters) {
      const now = work[counter], old = limit[counter];
      if (!Number.isSafeInteger(now) || !Number.isSafeInteger(old)) {
        failures.push(`${action}: ${counter} is not a count: ${old} -> ${now}`);
        continue;
      }
      if (now > most(counter, limit)) {
        failures.push(`${action}: ${counter} ${old} -> ${now}`);
      } else if (
        now < (counter === "bytes" ? old * (100 - bytesMargin) / 100 : old)
      ) {
        lower.push(`${action}: ${counter} ${old} -> ${now}`);
      }
    }
  }
  for (const action of Object.keys(limits)) {
    if (!Object.hasOwn(measured, action)) {
      failures.push(action + ": has a limit but was not measured");
    }
  }
  return { failures, lower };
}
