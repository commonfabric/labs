/**
 * What a test process says about its own tests, and how a run reads that
 * back as records.
 *
 * The test module (`../testing.ts`) writes it. When a test file loads, the
 * module writes the names of every test the file registered. As each test
 * finishes, the module writes how it went. Each test file appends to a file
 * of its own in the run's spool, `results-<ulid>.ndjson`, so concurrent
 * files never contend and a run killed part way through keeps what
 * finished.
 *
 * A run's owner reads the lines back with the kind and scope its
 * invocation ran under, and turns them into the records
 * `docs/specs/test-records.md` defines. The lines name each test as the
 * list of names that encloses it, so nothing here splits a joined name to
 * find out what holds what.
 */

import { join } from "@std/path";
import { ulid } from "@std/ulid";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  type Environment,
  readEnv,
  RECORDS_VARIANT_VARIABLE,
  recordsDir,
  writableSpool,
} from "./paths.ts";
import {
  isRepositoryPath,
  NAME_SEPARATOR,
  type TestIdentity,
  type TestRecord,
} from "./schema.ts";

/** What a results file's name starts with, inside the spool. */
export const RESULTS_PREFIX = "results-";

/** What it ends with; the whole name is `results-<ulid>.ndjson`. */
export const RESULTS_SUFFIX = ".ndjson";

/** How one test, or one group of tests, went. */
export type Outcome = "pass" | "fail" | "skip";

/** The tests one test file registered, written once its module loaded. */
export interface RegisteredLine {
  line: "registered";

  /** The repository-relative test file. */
  file: string;

  /**
   * Every test and every group of tests the file registered, each as the
   * names that enclose it, outermost first, ending with its own.
   */
  names: string[][];
}

/** How one test, or one group of tests, went. */
export interface ResultLine {
  line: "result";

  /** The repository-relative test file. */
  file: string;

  /** The names that enclose the test, outermost first, ending with its own. */
  name: string[];

  /**
   * For a group, `fail` only where the group failed on its own account: a
   * hook of its threw or never settled, the test holding steps threw, what
   * runs around it threw, or an error reached the file uncaught while it ran.
   * A group whose only failures are those of the tests inside it passed.
   */
  outcome: Outcome;

  /**
   * From the start of its hooks to the end of them, everything inside
   * included.
   */
  durationMs: number;

  /** Present on a group: a `describe`, or a test that ran steps. */
  container?: true;

  /** What a failure threw, where it threw something. */
  failure?: string;

  /**
   * Present on a result the run's skip list named: a skip the list asked
   * for, rather than one the test declared, or a step that ran only because
   * its test did. It is a fact about the run's share of the tests, not about
   * the test.
   */
  listed?: true;

  /**
   * The variant the process that ran the test was told its records carry,
   * in `CF_TEST_RECORDS_VARIANT`, where it was told one: the configuration
   * the test ran in, which places it with the suite running that one.
   */
  variant?: string;
}

/** The part of an open results file the writer uses. */
type ResultsFile = Pick<Deno.FsFile, "writeSync" | "close">;

const encoder = new TextEncoder();

/**
 * Appends results lines to one file in the run's spool. A write that fails
 * warns once and stops the writer: recording never fails a test.
 */
export class ResultsWriter {
  #file: ResultsFile | undefined;
  readonly #variant: string | undefined;

  private constructor(file: ResultsFile, variant: string | undefined) {
    this.#file = file;
    this.#variant = variant;
  }

  /**
   * A writer over a file the caller supplies, so that a test can supply one
   * whose writes fail.
   */
  static get accessForTestingOnly(): {
    create(file: ResultsFile): ResultsWriter;
  } {
    return { create: (file) => new ResultsWriter(file, undefined) };
  }

  /**
   * Opens a fresh results file in the active run's spool. Undefined when
   * recording is off, and when this process may not write into the spool,
   * which a process asked to record is not denied by accident: the run's
   * owner grants it. Its results carry the variant `env` names, if any.
   */
  static openForRun(env?: Environment): ResultsWriter | undefined {
    const dir = recordsDir(env);
    if (dir === undefined || !writableSpool(dir)) return undefined;
    try {
      Deno.mkdirSync(dir, { recursive: true });
      return new ResultsWriter(
        Deno.openSync(
          join(dir, `${RESULTS_PREFIX}${ulid()}${RESULTS_SUFFIX}`),
          {
            createNew: true,
            write: true,
          },
        ),
        readEnv(RECORDS_VARIANT_VARIABLE, env) || undefined,
      );
    } catch (error) {
      console.warn(
        `test records: cannot open a results file in ${dir}: ${error}`,
      );
      return undefined;
    }
  }

  /** Appends one line, whole, a result marked with the writer's variant. */
  write(line: RegisteredLine | ResultLine): void {
    const file = this.#file;
    if (file === undefined) return;
    const variant = this.#variant;
    const marked = line.line === "result" && variant !== undefined
      ? { ...line, variant }
      : line;
    const bytes = encoder.encode(JSON.stringify(marked) + "\n");
    try {
      for (let at = 0; at < bytes.length;) {
        at += file.writeSync(bytes.subarray(at));
      }
    } catch (error) {
      console.warn(`test records: cannot write a result: ${error}`);
      this.close();
    }
  }

  /** Closes the file. Writes after this are ignored. */
  close(): void {
    const file = this.#file;
    this.#file = undefined;
    try {
      file?.close();
    } catch {
      // A file a failed write already closed throws here.
    }
  }
}

/**
 * Whether a value is a list of names a line can carry. No name holds the
 * separator, which would make two lists one identity once joined.
 */
function isNames(value: unknown): value is string[] {
  return Array.isArray(value) && value.length > 0 &&
    value.every((name) =>
      typeof name === "string" && !name.includes(NAME_SEPARATOR)
    );
}

/**
 * Parses one results line. Undefined for anything that is not one, since a
 * line is read back across a process boundary.
 */
export function parseResultsLine(
  text: string,
): RegisteredLine | ResultLine | undefined {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return undefined;
  }
  if (!isObjectNotArray(value)) return undefined;
  const { line, file } = value;
  if (typeof file !== "string" || !isRepositoryPath(file)) return undefined;
  if (line === "registered") {
    const { names } = value;
    if (!Array.isArray(names) || !names.every(isNames)) return undefined;
    return { line, file, names };
  }
  if (line !== "result") return undefined;
  const { name, outcome, durationMs, container, failure, listed, variant } =
    value;
  if (!isNames(name)) return undefined;
  if (outcome !== "pass" && outcome !== "fail" && outcome !== "skip") {
    return undefined;
  }
  if (
    typeof durationMs !== "number" || !Number.isFinite(durationMs) ||
    durationMs < 0
  ) {
    return undefined;
  }
  if (container !== undefined && container !== true) return undefined;
  if (failure !== undefined && typeof failure !== "string") return undefined;
  if (listed !== undefined && listed !== true) {
    return undefined;
  }
  if (
    variant !== undefined && (typeof variant !== "string" || variant === "")
  ) {
    return undefined;
  }
  return {
    line,
    file,
    name,
    outcome,
    durationMs,
    ...(container === undefined ? {} : { container }),
    ...(failure === undefined ? {} : { failure }),
    ...(listed === undefined ? {} : { listed }),
    ...(variant === undefined ? {} : { variant }),
  };
}

/**
 * What separates a test's file from the rest of its name, where its names
 * are qualified by file.
 */
export const FILE_QUALIFIER = "::";

/** How a run records the results an invocation's tests write. */
export interface ResultsDeclaration {
  /** The kind every record is written under. */
  kind: string;

  /** The scope every record is written under. */
  scope: string;

  /**
   * Whether each test's name opens with its repository-relative file and
   * {@link FILE_QUALIFIER}, for tests whose names repeat across the files of
   * one scope. A results line names a test as its runner does, without the
   * file, and reading it adds the file to the outermost name; a skip list
   * holds the runner's names, so whatever writes one takes the file off
   * again with {@linkcode unqualifiedName}.
   */
  qualifiedByFile?: boolean;
}

/**
 * Where a test file's results are recorded and how they are named: the
 * declaration of the suite that ran it, in the variant it ran in, if any.
 */
export interface Placement extends ResultsDeclaration {
  /** The non-default configuration every record is written under. */
  variant?: string;
}

/** How `readResults()` turns lines into records. */
export interface ReadResultsOptions {
  /**
   * Where the results of `file`, written in `variant` or in none, are
   * recorded; undefined leaves them out. Asked once for each file and
   * variant.
   */
  place: (
    file: string,
    variant: string | undefined,
  ) => Placement | undefined | Promise<Placement | undefined>;

  /**
   * Results files to leave out, by name: those the spool already held when
   * the invocation whose results these are started, where the spool holds
   * the results of other invocations as well.
   */
  ignoring?: ReadonlySet<string>;

  /**
   * Whether the caller already knows a group, recorded from a file, as an
   * identity. A group it knows is recorded whenever it runs, rather than
   * only when it fails on its own account, so that its history holds its
   * passes too.
   */
  known?: (test: TestIdentity, file: string) => boolean;
}

/** What a spool's results files came to. */
export interface Results {
  /**
   * One for each test that ran or skipped itself, and each group recorded.
   */
  records: TestRecord[];

  /**
   * One for each test the run's skip list named. Kept apart from the
   * records, since what the run's share caused says nothing about the test;
   * the run that wrote the list knows which of them do, and reads all of
   * them to see that the file registered and reached each test.
   */
  listed: TestRecord[];

  /**
   * One for each outermost group: the milliseconds its hooks took, which is
   * what it took that none of `records` holds. Not tests, so nothing places
   * them among the records.
   */
  hooks: TestRecord[];

  /** The message each failing record's test threw, where it threw one. */
  failures: Map<TestRecord, string>;

  /** A line no reader accepts, or a torn final line, by file. */
  warnings: string[];
}

/** The names of the results files a spool holds, in order. */
export async function resultsFiles(dir: string): Promise<string[]> {
  const names: string[] = [];
  try {
    for await (const entry of Deno.readDir(dir)) {
      if (
        entry.isFile && entry.name.startsWith(RESULTS_PREFIX) &&
        entry.name.endsWith(RESULTS_SUFFIX)
      ) {
        names.push(entry.name);
      }
    }
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  return names.toSorted();
}

/**
 * The identity's name of the test of `file` its runner knows as `name`,
 * where names are qualified by file: the file and {@link FILE_QUALIFIER}
 * before it. The file's own group already says which file it is, and keeps
 * the one name it has. {@linkcode unqualifiedName} takes the file off again.
 */
export function qualifiedName(file: string, name: string): string {
  return name === file ? name : `${file}${FILE_QUALIFIER}${name}`;
}

/**
 * `name`, a results line's names, with its outermost name qualified as
 * {@linkcode qualifiedName} qualifies the whole of it.
 */
function qualified(file: string, name: readonly string[]): string[] {
  return name.map((part, at) => at === 0 ? qualifiedName(file, part) : part);
}

/**
 * The name a test's runner knows it by, for a test of `file` whose
 * identity's name `name` is qualified by file. The file's own group is
 * known by the file's path on both sides.
 *
 * @throws where `name` does not open with the file, which no name read
 * from that file's results does.
 */
export function unqualifiedName(file: string, name: string): string {
  if (name === file) return name;
  const prefix = `${file}${FILE_QUALIFIER}`;
  if (!name.startsWith(prefix)) {
    throw new Error(`the test name ${name} is not qualified by ${file}`);
  }
  return name.slice(prefix.length);
}

/**
 * The lines of each results file a spool holds, which is to say of each
 * process that wrote one, but those `ignoring` names, and what could not be
 * read.
 */
async function linesIn(
  dir: string,
  ignoring: ReadonlySet<string> = new Set(),
): Promise<{
  processes: (RegisteredLine | ResultLine)[][];
  warnings: string[];
}> {
  const processes: (RegisteredLine | ResultLine)[][] = [];
  const warnings: string[] = [];
  for (const name of await resultsFiles(dir)) {
    if (ignoring.has(name)) continue;
    const texts = (await Deno.readTextFile(join(dir, name))).split("\n");
    const tail = texts.pop();
    if (tail !== undefined && tail.length > 0) {
      warnings.push(`dropped a torn final line in ${name}`);
    }
    const parsed: (RegisteredLine | ResultLine)[] = [];
    for (const text of texts) {
      const line = parseResultsLine(text);
      if (line === undefined) {
        warnings.push(`dropped a line no reader accepts in ${name}`);
      } else {
        parsed.push(line);
      }
    }
    processes.push(folded(parsed, name, warnings));
  }
  return { processes, warnings };
}

/**
 * One process's lines, from the results file `source`, with the results it
 * wrote more than once for one name folded into one. The test module writes
 * a file's own group more than once: as failed before each run of the
 * file's own hooks, which may never finish, again once they have, again as
 * the file unloads, and again for each error that reaches the file after
 * that. The last of those is the group's.
 * Any other second line is dropped with a warning.
 */
function folded(
  lines: readonly (RegisteredLine | ResultLine)[],
  source: string,
  warnings: string[],
): (RegisteredLine | ResultLine)[] {
  const byName = new Map<string, number>();
  const kept: (RegisteredLine | ResultLine)[] = [];
  for (const line of lines) {
    if (line.line !== "result") {
      kept.push(line);
      continue;
    }
    const key = keyOf(line.file, line.name);
    const earlier = byName.get(key);
    if (earlier === undefined) {
      byName.set(key, kept.length);
      kept.push(line);
    } else if (line.name.length === 1 && line.name[0] === line.file) {
      kept[earlier] = line;
    } else {
      warnings.push(
        `dropped a second result for ${
          line.name.join(NAME_SEPARATOR)
        } in ${source}`,
      );
    }
  }
  return kept;
}

/** A key naming one test of one file, for the maps below. */
function keyOf(file: string, name: readonly string[]): string {
  return JSON.stringify([file, ...name]);
}

/**
 * Reads the results files a spool holds and turns them into records where
 * `options.place` places them.
 *
 * Every test is a record. A group is one where it failed on its own
 * account, or where the caller knows it, and it then takes the time it
 * spent outside the groups and tests directly inside it.
 */
export async function readResults(
  dir: string,
  options: ReadResultsOptions,
): Promise<Results> {
  const { processes, warnings } = await linesIn(dir, options.ignoring);
  // Where each file's results in each variant go, by file and variant.
  const placements = new Map<string, Placement | undefined>();
  const placed = (line: ResultLine) => keyOf(line.file, [line.variant ?? ""]);
  for (const line of processes.flat()) {
    if (line.line !== "result" || placements.has(placed(line))) continue;
    placements.set(placed(line), await options.place(line.file, line.variant));
  }
  const records: TestRecord[] = [];
  const listed: TestRecord[] = [];
  const hooks: TestRecord[] = [];
  const failures = new Map<TestRecord, string>();
  // Each process's times are its own: two processes may run one file.
  for (const lines of processes) {
    // Each result with the identity it is recorded under, where it is.
    const results: (ResultLine & { test: TestIdentity })[] = [];
    for (const line of lines) {
      if (line.line !== "result") continue;
      const placement = placements.get(placed(line));
      if (placement === undefined) continue;
      const { kind, scope, variant, qualifiedByFile } = placement;
      const name = qualifiedByFile
        ? qualified(line.file, line.name)
        : line.name;
      results.push({
        ...line,
        test: {
          k: kind,
          s: scope,
          n: name.join(NAME_SEPARATOR),
          ...(variant === undefined ? {} : { v: variant }),
        },
      });
    }

    // What the groups and tests directly inside each group took between
    // them.
    const inside = new Map<string, number>();
    for (const result of results) {
      if (result.name.length < 2) continue;
      const parent = keyOf(result.file, result.name.slice(0, -1));
      inside.set(parent, (inside.get(parent) ?? 0) + result.durationMs);
    }

    // The milliseconds the records inside each outermost group hold.
    const held = new Map<string, number>();
    for (const result of results) {
      const { test } = result;
      if (
        result.container === true && result.outcome !== "fail" &&
        !(options.known?.(test, result.file) ?? false)
      ) {
        continue;
      }
      const durationMs = result.container === true
        ? Math.max(
          0,
          result.durationMs -
            (inside.get(keyOf(result.file, result.name)) ?? 0),
        )
        : result.durationMs;
      const record: TestRecord = {
        line: "record",
        test,
        outcome: result.outcome,
        durationMs: Math.round(durationMs),
        file: result.file,
      };
      if (result.listed === true) {
        listed.push(record);
        continue;
      }
      records.push(record);
      if (result.outcome === "fail" && result.failure !== undefined) {
        failures.set(record, result.failure);
      }
      const outermost = keyOf(result.file, result.name.slice(0, 1));
      held.set(outermost, (held.get(outermost) ?? 0) + durationMs);
    }

    for (const result of results) {
      if (result.container !== true || result.name.length !== 1) continue;
      hooks.push({
        line: "record",
        test: result.test,
        outcome: result.outcome,
        durationMs: Math.round(Math.max(
          0,
          result.durationMs -
            (held.get(keyOf(result.file, result.name)) ?? 0),
        )),
        file: result.file,
      });
    }
  }

  return { records, listed, hooks, failures, warnings };
}

/**
 * Every name each test file in a spool registered, by repository-relative
 * file, joined, and qualified by the file where `declaration` says names
 * are. A file is named here once its module loaded, so the names under it
 * are every test and group it holds; a file whose module did not load is
 * not named, and nothing here says what it holds.
 */
export async function readRegistered(
  dir: string,
  declaration?: Pick<ResultsDeclaration, "qualifiedByFile">,
): Promise<Map<string, Set<string>>> {
  const registered = new Map<string, Set<string>>();
  for (const lines of (await linesIn(dir)).processes) {
    for (const line of lines) {
      if (line.line !== "registered") continue;
      const names = registered.get(line.file) ?? new Set();
      registered.set(line.file, names);
      for (const name of line.names) {
        const named = declaration?.qualifiedByFile
          ? qualified(line.file, name)
          : name;
        names.add(named.join(NAME_SEPARATOR));
      }
    }
  }
  return registered;
}
