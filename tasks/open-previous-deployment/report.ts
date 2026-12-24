/** Compares what two servers did with copies of one deployment. */

/** One thing that a server was asked for. */
export interface Item {
  /** What came out, or why nothing did. */
  readonly value: string;
  /** What has to come out, where that is known without the other server. */
  readonly expected?: string;
}

/** What one server did with a deployment. */
export interface Outcome {
  readonly items: ReadonlyMap<string, Item>;
  readonly log: readonly string[];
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
 * passes over. The check waits for the call that the rule makes.
 */
const EXPECTED_LINES = [/^Rule did not run for /];

/** Replaces what differs between two runs in a line of a log. */
export function normalized(line: string): string {
  return line
    .replaceAll(/did:[a-z]+:\w+/g, "did")
    .replaceAll(/\b(space)#[0-9a-f]+/g, "$1")
    .replaceAll(/\b[0-9a-f]{12,}\b/g, "id")
    .replaceAll(/\d+/g, "0");
}

/** Shortens a long value for the report. */
function short(value: string): string {
  return value.length > 400 ? `${value.slice(0, 400)}…` : value;
}

function works({ value, expected }: Item, other?: Item): boolean {
  return value === (expected ?? other?.value);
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
      failures.push(`${name}: the checked server did not come to this`);
      continue;
    }
    if (works(after, before)) {
      if (before && !works(before, after)) {
        repairs.push(`${name}: was ${short(before.value)}`);
      }
      continue;
    }
    const wanted = after.expected ?? before?.value ?? "nothing";
    const text = `${name}: expected ${short(wanted)}, got ${
      short(after.value)
    }`;
    if (before && !works(before, after) && after.expected !== undefined) {
      notices.push(`${text}. The previous server gives ${short(before.value)}`);
    } else failures.push(text);
  }
  const known = new Set(control.log.map(normalized));
  for (const line of checked.log) {
    if (EXPECTED_LINES.some((kind) => kind.test(line))) continue;
    if (known.has(normalized(line))) continue;
    known.add(normalized(line));
    failures.push(`The server logs what the previous one does not: ${line}`);
  }
  return { failures, notices, repairs };
}
