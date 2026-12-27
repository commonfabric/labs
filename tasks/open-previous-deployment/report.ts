/** Compares what two servers did with copies of one deployment. */

import type { Line } from "./cf.ts";

/** One thing that a server was asked for. */
export interface Item {
  /** What came out, or why nothing did. */
  readonly value: string;
  /** What has to come out. */
  readonly expected: string;
  /** The queue of calls between spaces, where the value is not as expected. */
  readonly state?: readonly string[];
}

/** What one server did with a deployment. */
export interface Outcome {
  readonly items: ReadonlyMap<string, Item>;
  readonly log: readonly Line[];
}

/** What the comparison found. */
export interface Verdict {
  /** What works with the control server and not with the checked one. */
  readonly failures: string[];
  /** What does not work with the control server either. */
  readonly notices: string[];
  /** What works with the checked server and not with the control server. */
  readonly repairs: string[];
}

/**
 * The kinds of log lines that say nothing about the checked server. A rule is
 * tried for each person who could run it, and the server logs each person it
 * passes over. The check waits for the call that the rule makes. The check
 * configures its web service in two fields, and a server can say which one
 * it uses to send requests. A server also names each plan it compiled
 * again (LIFE-99).
 */
const READS_SINKS =
  /^The field "sinks" of the configuration only identifies stored answers\./;
const IGNORES_SERVICES =
  /^This release does not read the field "services" of the configuration\./;
const EXPECTED_LINES = [
  /^Rule did not run for /,
  READS_SINKS,
  IGNORES_SERVICES,
  /^Plan [0-9a-f]+: replaced by [0-9a-f]+$/,
  /^Plan [0-9a-f]+: stays as it is: This compiler gives the same plan$/,
];

/** Replaces what differs between two runs in a line of a log. */
export function normalized(line: string): string {
  return line
    .replaceAll(/did:[a-z]+:\w+/g, "did")
    .replaceAll(/\b(space)#[0-9a-f]+/g, "$1")
    .replaceAll(/\b[0-9a-f]{12,}\b/g, "id")
    .replaceAll(/\d+/g, "0");
}

/** Shortens a long value for the report. */
function short(value: string, limit = 400): string {
  return value.length > limit ? `${value.slice(0, limit)}…` : value;
}

function works(item?: Item): boolean {
  return item !== undefined && item.value === item.expected;
}

/** Judges the outcome of the checked server by the one of the control. */
export function compare(control: Outcome, checked: Outcome): Verdict {
  const failures: string[] = [];
  const notices: string[] = [];
  const repairs: string[] = [];
  for (
    const name of new Set([...control.items.keys(), ...checked.items.keys()])
  ) {
    const before = control.items.get(name);
    const after = checked.items.get(name);
    if (!after) {
      const list = before && !works(before) ? notices : failures;
      list.push(`${name}: the checked server did not come to this`);
    } else if (!works(after)) {
      const { value, expected } = after;
      const text = `${name}: expected ${short(expected)}, got ${short(value)}`;
      if (before && !works(before)) {
        notices.push(
          `${text}. The previous server gives ${short(before.value)}`,
        );
      } else failures.push(text);
    } else if (before && !works(before)) {
      repairs.push(`${name}: was ${short(before.value)}`);
    }
  }
  const known = new Set(control.log.map(({ text }) => normalized(text)));
  // The reservation for /held stays with its sink until it expires or the
  // control server returns. The named service must still answer the page,
  // and none of the three answered requests can reach it again.
  if (
    control.log.some(({ text }) => IGNORES_SERVICES.test(text)) &&
    checked.log.some(({ text }) => READS_SINKS.test(text)) &&
    works(checked.items.get("a request without an answer gets one")) &&
    works(checked.items.get("answered requests are not sent again"))
  ) {
    known.add(
      "Stored requests wait for a service that this server no longer has",
    );
  }
  for (const { text: line } of checked.log) {
    if (EXPECTED_LINES.some((kind) => kind.test(line))) continue;
    if (known.has(normalized(line))) continue;
    known.add(normalized(line));
    failures.push(`The server logs what the previous one does not: ${line}`);
  }
  return { failures, notices, repairs };
}

/** The time of day at `at`, in UTC, as the log of a workflow run has it. */
export function clock(at: number): string {
  return new Date(at).toISOString().slice(11, 23);
}

/**
 * Returns a Markdown table of every item and what each server did with it.
 * `again` has the items of the previous server on what the new one left.
 */
export function table(
  control: Outcome,
  checked: Outcome,
  again: Outcome["items"],
): string[] {
  const cell = (item?: Item) => {
    if (!item) return "not tried";
    if (works(item)) return "as expected";
    return short(item.value)
      .replaceAll("\n", " ")
      .replaceAll("<", "&lt;")
      .replaceAll("|", "\\|");
  };
  const names = new Set([...control.items.keys(), ...checked.items.keys()]);
  return [
    "| Item | Previous server | New server |",
    "| --- | --- | --- |",
    ...[...names].map((name) => {
      const [before, after] = [control, checked].map((o) => o.items.get(name));
      return `| ${name} | ${cell(before)} | ${cell(after)} |`;
    }),
    ...[...again].map(([name, item]) => `| ${name} | ${cell(item)} | |`),
  ];
}

/** Returns `lines` as a block that a reader of the report can unfold. */
function folded(title: string, lines: readonly string[]): string[] {
  const text = lines.map((line) => short(line, 2000).replaceAll("```", "'''"));
  return [
    ...["<details>", `<summary>${title}</summary>`, "", "```text"],
    ...[...text, "```", "", "</details>", ""],
  ];
}

/** How many of the last lines of each log the report shows. */
const LOG_LINES = 200;

/** How many states of the queue the report shows for each server. */
const STATES = 10;

/**
 * Returns what helps to find the cause of a failure: the queue of calls
 * between spaces when an item failed, and the end of each log. The keys of
 * `items` and `logs` say which server they belong to.
 */
export function diagnosis(
  items: ReadonlyMap<string, Outcome["items"]>,
  logs: ReadonlyMap<string, readonly Line[]>,
): string[] {
  const states = [...items].flatMap(([server, found]) =>
    [...found].filter(([, { state }]) => state).slice(0, STATES)
      .flatMap(([name, { state }]) =>
        folded(`${server}: the queue when "${name}" failed`, state!)
      )
  );
  const ends = [...logs].flatMap(([server, log]) =>
    folded(
      `${server}: the last ${LOG_LINES} lines of the log`,
      log.slice(-LOG_LINES).map(({ at, text }) => `${clock(at)} ${text}`),
    )
  );
  return [...states, ...ends];
}
