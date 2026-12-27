/**
 * The run-owner side of local test recording: stamping a spool with the
 * run's context while its facts are certainly true, shipping a spool as one
 * gzipped object whose deterministic name makes re-shipping harmless, and
 * sweeping the spool root for orphans whose owners died. Every path here
 * fails open with a warning: recording never fails a run, and the uploader
 * makes exactly one attempt per spool. Each function takes the repository
 * a run records for, whose name the run is stamped with, whose store it
 * ships to, and whose topology says what the results its tests wrote are
 * recorded as.
 *
 *   records-local -- <command...>
 *
 * runs a command, in the directory it was started in, as one recorded run,
 * for an entry point that is not written in TypeScript: its producers join
 * the run through CF_TEST_RECORDS_DIR, and name their files relative to
 * CF_TEST_ROOT, that directory with every symbolic link resolved. The
 * command's status is the status.
 */

import { ulid } from "@std/ulid";
import {
  agentLabel,
  buildObjectBody,
  createObject,
  createRunSpool,
  defaultSpoolRoot,
  deleteSpool,
  type Environment,
  gzipText,
  type HeldSpool,
  KeyRefusedError,
  listSpools,
  listStagingSpools,
  localObjectName,
  readEnv,
  readResults,
  readSpool,
  RECORD_SCHEMA_VERSION,
  RECORDS_DIR_VARIABLE,
  RECORDS_KEY_FILE_VARIABLE,
  recordsDir,
  type ResultsDeclaration,
  ROOT_VARIABLE,
  type RunContext,
  STORE_WRITE_SCOPE,
  type TestRecord,
  tokenFromKey,
  tryAdoptSpool,
} from "@commonfabric/test-support/records";
import {
  commitMoment,
  parseSeed,
  SHUFFLE_SEED_VARIABLE,
} from "@commonfabric/test-support/shuffle";
import { signalChild } from "./child-signal.ts";
import {
  keyFilePath,
  type KeyNames,
  movedKeyPath,
  parsePersonalKeyFile,
  type PersonalKeyFile,
} from "./personal-key.ts";
import type { RecordsRepository } from "./record-store.ts";
import type { Repository } from "./repository.ts";

/**
 * A repository as a run that records locally sees it: where its records go,
 * the suites whose commands say what a test file's results are recorded
 * as, and where the personal key it ships with lives (`KeyBroker.names`).
 */
export type LocalRepository =
  & RecordsRepository
  & Pick<Repository, "topology">
  & { keyNames: KeyNames };

/** Writes a warning about recording to the console. */
function warnOnConsole(message: string): void {
  console.warn(`test records: ${message}`);
}

async function git(
  cwd: string,
  ...args: string[]
): Promise<string | undefined> {
  try {
    const { code, stdout } = await new Deno.Command("git", {
      args,
      cwd,
      stdout: "piped",
      stderr: "null",
    }).output();
    if (code !== 0) return undefined;
    return new TextDecoder().decode(stdout).trim();
  } catch {
    return undefined;
  }
}

/** What git said about the checkout a local run started in. */
interface CheckoutFacts {
  /** Output of `git rev-parse HEAD`; absent outside a repository. */
  commit?: string | undefined;

  /** Output of `git branch --show-current`; empty on a detached checkout. */
  branch?: string | undefined;

  /** Output of `git status --porcelain`; empty when the tree is clean. */
  status?: string | undefined;

  /** The seed the run's test runners shuffle their order by. */
  shuffleSeed?: number;
}

/**
 * Composes the context of a local run from what git said about the
 * checkout. A commit git could not name is recorded as "unknown". The
 * branch is carried only when git named one, so a detached checkout is
 * stamped without a branch. Any status output at all marks the tree dirty.
 */
export function composeLocalContext(
  repository: RecordsRepository,
  facts: CheckoutFacts,
  env: Environment = Deno.env.get,
): RunContext {
  const context: RunContext = {
    schema: RECORD_SCHEMA_VERSION,
    line: "context",
    reportId: ulid(),
    repo: repository.name,
    commit: facts.commit ?? "unknown",
    dirty: facts.status !== undefined && facts.status.length > 0,
    env: "local",
    os: Deno.build.os,
    arch: Deno.build.arch,
    denoVersion: Deno.version.deno,
    startedAt: new Date().toISOString(),
  };
  if (facts.branch !== undefined && facts.branch.length > 0) {
    context.branch = facts.branch;
  }
  if (facts.shuffleSeed !== undefined) context.shuffleSeed = facts.shuffleSeed;
  const agent = agentLabel(env);
  if (agent !== undefined) context.agent = agent;
  return context;
}

/**
 * The context of a local run, captured at start: the commit and branch the
 * run actually began against, so a branch switch mid-run cannot mis-stamp
 * it, and the seed its test runners shuffle by. Runs git in `cwd` and
 * composes the context from its answers.
 */
export async function buildLocalContext(
  repository: RecordsRepository,
  cwd: string,
  env: Environment = Deno.env.get,
): Promise<RunContext> {
  const commit = await git(cwd, "rev-parse", "HEAD");
  return composeLocalContext(repository, {
    commit,
    branch: await git(cwd, "branch", "--show-current"),
    status: await git(cwd, "status", "--porcelain"),
    // The seed of the commit already read, so a checkout that moves
    // while the run starts cannot pair one commit with another's order.
    shuffleSeed: parseSeed(
      readEnv(SHUFFLE_SEED_VARIABLE, env),
      (commit === undefined ? undefined : commitMoment(cwd, commit)) ??
        new Date(),
    ),
  }, env);
}

/**
 * The text of the key file at a path, read where the key tool moved it
 * when the path is the legacy one and nothing is there any more.
 */
function readKeyFile(names: KeyNames, path: string): string {
  try {
    return Deno.readTextFileSync(path);
  } catch (error) {
    const moved = movedKeyPath(names, path);
    if (!(error instanceof Deno.errors.NotFound) || moved === undefined) {
      throw error;
    }
    return Deno.readTextFileSync(moved);
  }
}

/**
 * Reads and parses the personal key file `names` describes: the one the
 * environment names, and otherwise the one the key tool installs. A
 * workstation with no key installed has not opted in, so its absence is
 * silent; an empty name turns recording off with a key installed.
 */
export function readPersonalKey(
  names: KeyNames,
  env: Environment = Deno.env.get,
): PersonalKeyFile | undefined {
  const named = readEnv(RECORDS_KEY_FILE_VARIABLE, env);
  const path = named ?? keyFilePath(names, env);
  if (path === undefined || path.length === 0) return undefined;
  let text: string;
  try {
    text = readKeyFile(names, path);
  } catch (error) {
    if (named === undefined && error instanceof Deno.errors.NotFound) {
      return undefined;
    }
    warnOnConsole(`cannot read the reporting key at ${path}: ${error}`);
    return undefined;
  }
  const key = parsePersonalKeyFile(text);
  if (key === undefined) {
    warnOnConsole(`${path} is not a personal test-records key file`);
  }
  return key;
}

/** What shipping a spool needs. */
export interface Shipper {
  /** The key whose holder's prefix spools ship under. */
  key: PersonalKeyFile;

  repository: LocalRepository;

  /**
   * The root of the checkout whose topology places the results a spool
   * holds, absolute; undefined where the run started outside one.
   */
  checkout: string | undefined;
}

/** How an entry point participates in recording. */
export type RunRecording =
  | { mode: "off" }
  | { mode: "join"; dir: string }
  | Shipper & {
    mode: "own";
    spool: HeldSpool;
    context: RunContext;
    spoolRoot: string;

    /**
     * The working tree the run tests: its producers name their files
     * relative to it, and its topology places their results. It is the
     * entry point's working directory, with every symbolic link resolved;
     * `deno task` starts a task the root manifest defines in the root, from
     * whichever member directory it was typed in.
     */
    checkout: string;
  };

/**
 * Decides this entry point's role. An entry point that finds the records
 * variable already set joins the enclosing run as a producer. Otherwise,
 * with a personal key present, it owns a run for `repository`: it creates
 * and stamps a spool for its producers and ships it when the run ends.
 * With neither, recording is off.
 */
export async function startRunRecording(
  repository: LocalRepository,
  env: Environment = Deno.env.get,
): Promise<RunRecording> {
  const joined = recordsDir(env);
  if (joined !== undefined) return { mode: "join", dir: joined };
  const key = readPersonalKey(repository.keyNames, env);
  if (key === undefined) return { mode: "off" };
  const spoolRoot = defaultSpoolRoot(env);
  if (spoolRoot === undefined) {
    warnOnConsole("no spool root: neither XDG_CACHE_HOME nor HOME is set");
    return { mode: "off" };
  }
  try {
    const checkout = Deno.realPathSync(Deno.cwd());
    const context = await buildLocalContext(repository, checkout, env);
    const spool = await createRunSpool(spoolRoot, context);
    return {
      mode: "own",
      repository,
      checkout,
      spool,
      context,
      key,
      spoolRoot,
    };
  } catch (error) {
    warnOnConsole(`cannot record this run under ${spoolRoot}: ${error}`);
    return { mode: "off" };
  }
}

/**
 * Injectable transport and warnings, so tests ship to a stub instead of the
 * store and read what was warned.
 */
export interface ShipDeps {
  mintToken?: (key: PersonalKeyFile) => Promise<string>;
  fetchImpl?: typeof fetch;

  /** Where warnings go; the console, prefixed, where not given. */
  warn?: (message: string) => void;
}

/**
 * The records the results files in a spool come to, as a lane running each
 * test file would record them: under the kind and scope the command of the
 * suite holding the file as a unit declares for its results, and in that
 * suite's variant, the suite being the one whose variant the file's tests
 * ran in. A file no such command declares results for, or several declare
 * different ones for, is left out with a warning. A skip a skip list asked
 * for says nothing about the test, so none ships.
 */
async function placedResults(
  dir: string,
  shipper: Shipper,
  warn: (message: string) => void,
): Promise<TestRecord[]> {
  const root = shipper.checkout;
  // Read only for a spool holding results, and then once.
  let topology: ReturnType<LocalRepository["topology"]> | undefined;
  const read = await readResults(dir, {
    place: async (file, variant) => {
      const which = variant === undefined ? file : `${file} in ${variant}`;
      if (root === undefined) {
        warn(
          `the results of ${which} are not recorded: no checkout places them`,
        );
        return undefined;
      }
      topology ??= shipper.repository.topology(root);
      const declarations = new Map<string, ResultsDeclaration>();
      for (const suite of await topology) {
        if (suite.variant !== variant || !suite.units.includes(file)) continue;
        const invocations = await suite.command(
          [{ unit: file, skip: [] }],
          { root, outputDir: dir, spoolDir: dir },
        );
        for (const { results } of invocations) {
          if (results === undefined) continue;
          const by = results.qualifiedByFile ? " by file" : "";
          declarations.set(`${results.kind}/${results.scope}${by}`, results);
        }
      }
      const [declaration, ...others] = declarations.values();
      if (declaration === undefined || others.length > 0) {
        warn(
          `the results of ${which} are not recorded: suites record them as ` +
            `${[...declarations.keys()].join(", ") || "nothing"}`,
        );
        return undefined;
      }
      return { ...declaration, ...(variant === undefined ? {} : { variant }) };
    },
  });
  for (const warning of read.warnings) warn(warning);
  return read.records;
}

/**
 * Ships one spool: gathers its fragments and the records its results files
 * come to, uploads one gzipped object under the key holder's own prefix in
 * the repository's store, says so on standard error, and deletes the
 * directory. Returns true when the spool was shipped (or was already in the
 * store) and deleted. One attempt; failure leaves the spool for a later
 * sweep. The spool root is shared by every repository a person runs tests
 * in, so a spool stamped with another repository's name is left, silently,
 * for that repository's own sweep, and false returned.
 */
export async function shipSpool(
  dir: string,
  shipper: Shipper,
  deps: ShipDeps = {},
): Promise<boolean> {
  const { key, repository } = shipper;
  const contents = await readSpool(dir);
  // A spool with no readable context names no repository, and is reported
  // by whichever sweep reaches it.
  if (
    contents.context !== undefined &&
    contents.context.repo !== repository.name
  ) {
    return false;
  }
  const warn = deps.warn ?? warnOnConsole;
  for (const warning of contents.warnings) warn(warning);
  if (contents.context === undefined) {
    warn(`spool ${dir} has no readable context; leaving it in place`);
    return false;
  }
  try {
    const body = buildObjectBody(contents.context, [
      ...contents.records,
      ...await placedResults(dir, shipper, warn),
    ]);
    const gzipped = await gzipText(body);
    const token = await (deps.mintToken?.(key) ??
      tokenFromKey(key, STORE_WRITE_SCOPE));
    const name = `${repository.store.records}/submissions/local/` +
      `${key.cf_username}/${localObjectName(contents.context)}`;
    const result = await createObject({
      bucket: repository.store.bucket,
      name,
      body: gzipped,
      token,
      contentType: "application/x-ndjson",
      contentEncoding: "gzip",
      fetch: deps.fetchImpl,
    });
    if (result === "exists") {
      warn(`${name} was already in the store; treating it as shipped`);
    } else {
      // On standard error, since a program may be reading what the command
      // a recorder wraps writes to standard output.
      console.error(
        `test records: shipped a run of ${repository.name} to ` +
          `gs://${repository.store.bucket}/${repository.store.records}`,
      );
    }
    await deleteSpool(dir);
    return true;
  } catch (error) {
    warn(
      error instanceof KeyRefusedError
        ? `Google no longer accepts the reporting key (${error.message}), ` +
          "so test runs here are not reported; their records stay spooled, " +
          "and the key tool's setup command makes a new key"
        : `shipping ${dir} failed; it stays for a later sweep: ${error}`,
    );
    return false;
  }
}

/**
 * Sweeps the spool root: adopts every directory whose owner no longer
 * holds its lock — the kernel released it on the owner's death — and ships
 * each one under its own stamped context. Directories with live owners are
 * skipped, which is what makes sweeping safe with any number of parallel
 * runs. Never throws.
 */
export async function sweepSpools(
  root: string,
  shipper: Shipper,
  ownDir: string | undefined,
  deps: ShipDeps = {},
): Promise<void> {
  const warn = deps.warn ?? warnOnConsole;
  for (const dir of await listSpools(root)) {
    if (dir === ownDir) continue;
    const adopted = await tryAdoptSpool(dir);
    if (adopted === undefined) continue;
    try {
      await shipSpool(dir, shipper, deps);
    } finally {
      adopted.close();
    }
  }
  // A staging directory is a spool whose owner died before renaming it
  // into place; no producer ever pointed at it, so it holds nothing to
  // ship and is deleted.
  for (const dir of await listStagingSpools(root)) {
    const adopted = await tryAdoptSpool(dir);
    if (adopted === undefined) continue;
    try {
      await deleteSpool(dir);
    } catch (error) {
      warn(`deleting abandoned ${dir} failed: ${error}`);
    } finally {
      adopted.close();
    }
  }
}

/**
 * Finishes an owned run: ships its spool, then sweeps the root for
 * orphans. Never throws.
 */
export async function finishRunRecording(
  recording: RunRecording,
  deps: ShipDeps = {},
): Promise<void> {
  if (recording.mode !== "own") return;
  try {
    await shipSpool(recording.spool.dir, recording, deps);
  } finally {
    recording.spool.close();
  }
  await sweepSpools(recording.spoolRoot, recording, recording.spool.dir, deps);
}

/**
 * Environment additions for an entry point's children: producers join the
 * owned run through the records variable, name the files they test relative
 * to the root variable, and shuffle by the seed the run is stamped with. A
 * run that joined one is given nothing here: whoever owns it set these.
 */
export function recordingChildEnv(
  recording: RunRecording,
): Record<string, string> {
  if (recording.mode === "own") {
    const { shuffleSeed } = recording.context;
    return {
      [RECORDS_DIR_VARIABLE]: recording.spool.dir,
      [ROOT_VARIABLE]: recording.checkout,
      ...(shuffleSeed === undefined
        ? {}
        : { [SHUFFLE_SEED_VARIABLE]: String(shuffleSeed) }),
    };
  }
  return {};
}

/**
 * How a wrapped command ended, and whether a signal asked this process to
 * stop before it did (`stopped`, false where absent). A command cut short
 * that way neither passed nor failed.
 */
export type WrappedStatus = Deno.CommandStatus & { stopped?: boolean };

/** Starts a wrapped command and resolves to how it ended. */
export type Spawn = (
  command: string,
  args: string[],
  cwd: string,
  env: Record<string, string>,
) => Promise<WrappedStatus>;

/** The signals that ask a run to stop, and the number of each. */
const STOP_SIGNALS = [["SIGHUP", 1], ["SIGINT", 2], ["SIGTERM", 15]] as const;

/** Whether this process shares a terminal with the commands it starts. */
function sharesTerminal(): boolean {
  return [Deno.stdin, Deno.stdout, Deno.stderr].some((stream) =>
    stream.isTerminal()
  );
}

/**
 * Runs `command` in `cwd` with `env` added to the environment, sharing this
 * process's standard input, output and error.
 *
 * A signal asking this process to stop is passed on to the command, whose
 * end this still waits for, so the command is writing nothing to the run's
 * spool once this returns. The status reports the signal that ended the
 * command, or else the first one passed on to it, even where the command
 * then exited with a status of its own.
 *
 * On a terminal (`terminal`), an interrupt is not passed on, since Ctrl-C
 * interrupts every process of the terminal's foreground group: the command
 * has its own, and many programs take a second one as an order to quit
 * without cleaning up. What it does with that interrupt decides its status.
 */
export async function spawnInherited(
  command: string,
  args: string[],
  cwd: string,
  env: Record<string, string>,
  terminal: boolean = sharesTerminal(),
): Promise<WrappedStatus> {
  let child: Deno.ChildProcess | undefined;
  let interrupted = false;
  let passedOn: Deno.CommandStatus | undefined;
  const listeners = STOP_SIGNALS.map(([signal, number]) => {
    const receive = () => {
      if (signal === "SIGINT" && terminal) {
        interrupted = true;
      } else if (child !== undefined && signalChild(child, signal)) {
        passedOn ??= { success: false, code: 128 + number, signal };
      }
    };
    return { signal, receive };
  });
  // Listening starts before the command does, so no signal can end this
  // process and leave the command running.
  for (const { signal, receive } of listeners) {
    Deno.addSignalListener(signal, receive);
  }
  try {
    child = new Deno.Command(command, {
      args,
      cwd,
      env,
      stdin: "inherit",
      stdout: "inherit",
      stderr: "inherit",
    }).spawn();
    const status = await child.status;
    return {
      ...(status.signal === null ? passedOn ?? status : status),
      stopped: interrupted || passedOn !== undefined,
    };
  } finally {
    for (const { signal, receive } of listeners) {
      Deno.removeSignalListener(signal, receive);
    }
  }
}

/**
 * Runs `program` with `args` through `spawn`, in `cwd` and with `childEnv`
 * added, and returns its exit status, or 127 when it cannot be started,
 * saying why on standard error under `label`. With it goes whether a signal
 * asked this process to stop before the command ended (`stopped`).
 */
export async function runWrapped(
  label: string,
  program: string,
  args: string[],
  cwd: string,
  childEnv: Record<string, string>,
  spawn: Spawn,
): Promise<{ code: number; stopped: boolean }> {
  try {
    const status = await spawn(program, args, cwd, childEnv);
    if (status.signal !== null) {
      console.error(
        `${label}: \`${program}\` terminated by \`${status.signal}\`.`,
      );
    }
    return { code: status.code, stopped: status.stopped ?? false };
  } catch (error) {
    console.error(`${label}: cannot run ${program}: ${error}`);
    return { code: 127, stopped: false };
  }
}

/**
 * What `main()` is handed: the repository, and live dependencies a test
 * replaces.
 */
export interface RecordsLocalDeps {
  /** The repository the run records for. */
  repository: LocalRepository;
  env?: Environment;
  spawn?: Spawn;
  ship?: ShipDeps;
}

/**
 * Runs `-- <command...>` in this process's working directory as one
 * recorded run, and returns the command's exit status, 127 when it cannot
 * be started, or 2 for a malformed command line.
 */
export async function main(
  args: readonly string[],
  deps: RecordsLocalDeps,
): Promise<number> {
  const [separator, program, ...rest] = args;
  if (separator !== "--" || program === undefined) {
    console.error("usage: records-local -- <command...>");
    return 2;
  }
  const { env = Deno.env.get, spawn = spawnInherited } = deps;
  const recording = await startRunRecording(deps.repository, env);
  const { code } = await runWrapped(
    "records-local",
    program,
    rest,
    Deno.cwd(),
    recordingChildEnv(recording),
    spawn,
  );
  await finishRunRecording(recording, deps.ship);
  return code;
}
