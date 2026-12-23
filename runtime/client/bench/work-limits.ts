/** Compares the work of each measured action with the limits in the repository. */

/** One action's work, summed over every request and socket it involves. */
export interface Work {
  /** Rows that SQLite returned to the server. */
  rowsRead: number;

  /** Relation rows that the server decoded. */
  rowsDecoded: number;

  /** SQLite virtual machine instructions in read statements. */
  steps: number;

  /** File syncs that SQLite requested. */
  syncs: number;

  /** Messages in both directions on the sockets of the measured people. */
  messages: number;

  /** Payload bytes of those messages. */
  bytes: number;
}

/** Work or limits by action name. */
export type Actions = Record<string, Work>;

/** The share by which bytes can exceed their limit. */
export const bytesMargin = 0.02;

const counters = [
  "rowsRead",
  "rowsDecoded",
  "steps",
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
  const total = { rowsRead: 0, rowsDecoded: 0, steps: 0, syncs: 0 };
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
    if (!Number.isSafeInteger(line.writer.syncs)) {
      throw new Error("Missing syncs in work log");
    }
    total.syncs += line.writer.syncs!;
  }
  return total;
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
      const most = counter === "bytes" ? old * (1 + bytesMargin) : old;
      if (now > most) {
        failures.push(`${action}: ${counter} ${old} -> ${now}`);
      } else if (now < (counter === "bytes" ? old * (1 - bytesMargin) : old)) {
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
