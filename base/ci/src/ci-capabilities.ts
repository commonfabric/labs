/**
 * The environment a suite needs before it can run, named rather than
 * implied.
 *
 * A lane works out the union of what its batches need, opens each one
 * once, and runs the batches inside it. Naming them is what lets several
 * ways of providing the same thing coexist: a repository may register one
 * capability that runs a server from source and another that runs it from
 * a built binary, and a suite says which it needs without the workflow or
 * the other suites knowing the difference.
 *
 * Every capability is idempotent: opening one that is already open is the
 * same as not opening it. The lane runner relies on that when a batch it
 * did not plan for turns out to need something already standing.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { clipped } from "./step-summary.ts";

/**
 * Running a command, as a capability does it: the output on success, and
 * a throw carrying that output on failure. Setup that half-worked is
 * worse than setup that did not, because the batch after it fails
 * somewhere unrelated.
 */
export type Exec = (
  command: string,
  args: readonly string[],
  options?: ExecOptions,
) => Promise<string>;

/** Where an `Exec` runs its command, and with what environment. */
export interface ExecOptions {
  /** The directory the command runs in. */
  cwd?: string;

  /** Variables added to the environment the command inherits. */
  env?: Record<string, string>;

  /** Whether the command inherits no environment, leaving it only `env`. */
  clearEnv?: boolean;

  /**
   * Whether the command writes to the lane's own output rather than having
   * it captured. Its output is then in the job's log as it is written, so a
   * command that stalls is seen stalling, and nothing it leaves running can
   * hold the call open by holding a pipe. The call returns an empty string,
   * and an error from it does not quote the output, which is in the log.
   */
  inheritOutput?: boolean;
}

/**
 * Starting a command that keeps running, as a capability does it: its
 * standard output is piped back, and its standard input and error are
 * connected to the null device.
 */
export type Spawn = (
  command: string,
  args: readonly string[],
  options?: ExecOptions,
) => SpawnedProcess;

/** A process a capability started. */
export interface SpawnedProcess {
  /** What the process writes to its standard output. */
  readonly stdout: ReadableStream<Uint8Array>;

  /** Settles once the process has exited. */
  readonly status: Promise<Deno.CommandStatus>;

  /** Sends the process a signal. Throws once the process has exited. */
  kill(signal: Deno.Signal): void;
}

/** What a capability was given to work with. */
export interface CapabilityContext {
  /** The repository root, absolute. */
  root: string;

  /**
   * Report what would happen and change nothing. A dry-run capability
   * still returns the environment it would export, so a plan printed
   * without a machine to run it on says what the batches would see.
   */
  dryRun: boolean;

  /**
   * Where a capability may write files it owns, such as a restored
   * compile cache or a server log.
   */
  workDir: string;

  /**
   * The tree a capability that builds something builds in and keeps what it
   * built under, absolute, in place of the root. A build rewrites files of
   * the tree it runs in while it runs, so a run that cannot vouch for what
   * the root holds, or whose root somebody is working in, names a copy of
   * the tree here.
   */
  buildFrom?: string;

  /**
   * How a capability runs a command. A caller that supplies one is
   * saying what the machine would have answered, which is the only way
   * setup that installs packages and starts servers can be exercised
   * without a machine that has neither.
   */
  exec?: Exec;

  /**
   * How a capability starts a process it keeps running, the way `exec`
   * runs one to completion. A test supplies one to stand in for the real
   * process.
   */
  spawn?: Spawn;

  /**
   * The GitHub token the lane took out of its own environment, for the
   * suites that declared they need one. Absent where the lane was handed
   * none.
   */
  githubToken?: string;

  /**
   * How a capability asks a server it started what it is serving. A
   * caller that supplies one is saying what the server would have
   * answered, the way `exec` says what the machine would have answered.
   */
  fetch?: typeof fetch;

  /**
   * Where opening says what it is doing, a line at a time: each
   * capability as it begins to open and once it has opened, and each
   * command a capability runs, before it runs. Setup captures the output of
   * most of its commands, so a step that never finishes is named in the log
   * only by the line said before it. Absent, opening says nothing.
   */
  report?: (line: string) => void;
}

/** A capability that has been opened. */
export interface OpenCapability {
  /** Environment the suites that asked for it run with. */
  env: Record<string, string>;

  /**
   * Files it writes that say what it did, for a lane that failed to
   * report. A capability outside the test process is the half of a
   * failure the test process cannot describe, and outside a job its work
   * directory goes when the lane ends, so there a log nobody names here
   * is gone.
   */
  logs?: readonly string[];

  /**
   * Why the coverage measured under it cannot be compared with that of a
   * run that found it as most runs do, in a word, such as `cold` for a
   * cache it found empty. A lane writes what its capabilities said here
   * beside its coverage, and a repository-wide figure read from such a
   * lane is kept out of the trend. Absent where its coverage compares.
   */
  incomparable?: string;

  /**
   * Shuts it down. Called once, in the reverse of the opening order.
   * Settles once what it opened has stopped, and rejects where it failed
   * to stop.
   */
  close(): Promise<void>;
}

/** One named piece of setup. */
export interface Capability {
  /** The name suites and the registry know it by. */
  id: string;

  /** What it provides, in words the job summary prints. */
  description: string;

  /**
   * Capabilities this one is built on. They are opened first, and their
   * environment is visible to this one.
   */
  needs?: readonly string[];

  /**
   * Whether opening it prepares a continuous-integration runner, installing
   * packages, relaxing a kernel setting, or deepening a shallow checkout,
   * rather than starting or naming something the suites reach. A run on a
   * workstation opens none of these, and its tests find the machine and the
   * checkout as their owner set them up.
   */
  preparesRunner?: true;

  /**
   * For one that prepares a runner, what a machine running `os` lacks that
   * opening it would have provided, or nothing where the machine has it. It
   * asks and changes nothing, so a run on a workstation can leave out the
   * suites needing what is not there rather than fail them.
   */
  missing?(
    context: Pick<CapabilityContext, "root" | "exec" | "report">,
    os?: typeof Deno.build.os,
  ): Promise<string | undefined>;

  /**
   * Where this is a platform, the kind of runner a lane runs on, when the
   * suites naming it run whole. Every suite a lane runs names exactly one
   * platform among its `needs`, and the lanes of each platform are packed
   * and counted apart. Opening one prepares nothing.
   */
  platform?: { fullRun: FullRun };

  open(context: CapabilityContext): Promise<OpenCapability>;
}

/**
 * When a platform's suites run whole, besides in a run of everything, such as
 * the nightly run or a pull request labelled `ci: full`. Under `every-push`,
 * every push to the default branch runs them whole, and a pull request runs
 * the tests its change makes mandatory and others chosen by score. Under
 * `nightly`, a pull request runs only the tests its change makes mandatory,
 * whatever scale its labels name, and starts no lane where there are none. A
 * push runs what a pull request of the same change would; a push whose base
 * is not an ancestor of it, such as a first or forced push, has no change to
 * go by and runs them whole.
 */
export type FullRun = "every-push" | "nightly";

/** A platform, which opening prepares nothing for. */
export function platform(
  id: string,
  description: string,
  fullRun: FullRun,
): Capability {
  return {
    id,
    description,
    platform: { fullRun },
    open: () => Promise.resolve(exported({})),
  };
}

/** Nothing to undo. */
const NOTHING = () => Promise.resolve();

/** An opened capability that exports `env` and owns no process. */
export function exported(env: Record<string, string>): OpenCapability {
  return { env, close: NOTHING };
}

/**
 * The search path that several capabilities' exported `PATH`s make
 * together: each one's own directories, in the order it gives them and the
 * capabilities resolve, then this process's path. A capability's own
 * directories are what it puts before this process's path, so one that is
 * on this process's path too still comes first. Each capability adds to the
 * path rather than replacing it, so a suite needing two of them finds both
 * one's tools and the other's.
 */
function mergedPath(
  paths: readonly string[],
  inherited = Deno.env.get("PATH") ?? "",
): string {
  const delimiter = Deno.build.os === "windows" ? ";" : ":";
  const merged = new Set<string>();
  for (const exportedPath of paths) {
    const own =
      inherited !== "" && exportedPath.endsWith(`${delimiter}${inherited}`)
        ? exportedPath.slice(0, -(inherited.length + 1))
        : exportedPath;
    for (const one of own.split(delimiter)) {
      if (one !== "") merged.add(one);
    }
  }
  for (const one of inherited.split(delimiter)) {
    if (one !== "") merged.add(one);
  }
  return [...merged].join(delimiter);
}

/** Runs a command on this machine, as an `Exec` does. */
export const run: Exec = async (command, args, options = {}) => {
  if (options.inheritOutput) {
    const { success, code } = await new Deno.Command(command, {
      ...commandOptions(args, options),
      stdin: "null",
      stdout: "inherit",
      stderr: "inherit",
    }).spawn().status;
    if (success) return "";
    throw new Error(`${command} ${args.join(" ")} exited ${code}`);
  }
  const result = await new Deno.Command(command, {
    ...commandOptions(args, options),
    stdout: "piped",
    stderr: "piped",
  }).output();
  const stdout = new TextDecoder().decode(result.stdout);
  if (result.success) return stdout;
  const stderr = new TextDecoder().decode(result.stderr);
  throw new Error(
    `${command} ${args.join(" ")} exited ${result.code}\n${stdout}${stderr}`,
  );
};

/** Starts a command on this machine, as a `Spawn` does. */
export const spawn: Spawn = (command, args, options = {}) =>
  new Deno.Command(command, {
    ...commandOptions(args, options),
    stdin: "null",
    stdout: "piped",
    stderr: "null",
  }).spawn();

/** A command's arguments and `ExecOptions`, as `Deno.Command` takes them. */
function commandOptions(
  args: readonly string[],
  { inheritOutput: _, ...options }: ExecOptions,
): Deno.CommandOptions {
  return { ...options, args: [...args] };
}

/** How this context runs commands. */
export function execOf(
  context: Pick<CapabilityContext, "exec" | "report">,
): Exec {
  const exec = context.exec ?? run;
  return (command, args, options) => {
    context.report?.(`ci-lane: running ${[command, ...args].join(" ")}`);
    return exec(command, args, options);
  };
}

/** How this context starts commands it keeps running. */
export function spawnOf(context: CapabilityContext): Spawn {
  const start = context.spawn ?? spawn;
  return (command, args, options) => {
    context.report?.(`ci-lane: starting ${[command, ...args].join(" ")}`);
    return start(command, args, options);
  };
}

/** A probe answering whether `command` is on the path. */
export function onPath(command: string): readonly string[] {
  return ["sh", "-c", `command -v ${command}`];
}

/** Whether a command runs and reports success. */
export async function succeeds(
  exec: Exec,
  command: readonly string[],
): Promise<boolean> {
  const [name, ...args] = command;
  try {
    await exec(name!, args);
    return true;
  } catch {
    return false;
  }
}

/**
 * The most seconds one `apt-get` command may take. It waits on mirrors nothing
 * here controls, and one that stalls would otherwise hold the lane until its
 * step's bound without a test having run. A command takes seconds when the
 * mirrors answer, so this stops only one that is not going to finish.
 */
const APT_BOUND_SECONDS = 300;

/** How long a stopped `apt-get` command gets before it is killed outright. */
const APT_KILL_AFTER_SECONDS = 30;

/**
 * Installs Debian packages, and does nothing where the probes say they
 * are already there.
 *
 * A probe is a command whose success means what one of the packages
 * provides is there. A package that puts a command on the path is
 * probed with `onPath`; a package whose point is a file is probed with
 * whatever answers about that file.
 *
 * Each command is bounded by a `timeout` running inside `sudo`, because the
 * lane has no permission to signal what `sudo` started. Its output goes to the
 * job's log, so a stall shows how far the command got.
 *
 * @throws where a command fails or reaches `APT_BOUND_SECONDS`.
 */
export async function apt(
  exec: Exec,
  packages: readonly string[],
  probes: readonly (readonly string[])[],
): Promise<void> {
  let missing = false;
  for (const probe of probes) {
    if (!await succeeds(exec, probe)) missing = true;
  }
  if (!missing) return;
  const aptGet = async (args: readonly string[]): Promise<void> => {
    try {
      await exec(
        "sudo",
        [
          "timeout",
          `--kill-after=${APT_KILL_AFTER_SECONDS}`,
          `${APT_BOUND_SECONDS}`,
          "apt-get",
          ...args,
        ],
        { inheritOutput: true },
      );
    } catch (error) {
      throw new Error(
        `could not install ${packages.join(", ")}: \`apt-get ${args[0]}\` ` +
          `failed or took more than ${APT_BOUND_SECONDS}s, and what it said ` +
          `is in the log above: ${describeFailure(error)}`,
        { cause: error },
      );
    }
  };
  await aptGet(["update"]);
  await aptGet(["install", "-y", "--no-install-recommends", ...packages]);
}

/**
 * The Deno toolchain and the workspace's dependencies. The job running the
 * lane sets both up before the lane starts, which is why opening this does
 * nothing: a lane that reached this code is running under Deno, and a
 * dependency install here would redo one the job already paid for.
 */
export const deno: Capability = {
  id: "deno",
  description: "the Deno toolchain and the workspace's dependencies",
  open: () => Promise.resolve(exported({})),
};

/** `jq`, installed where the runner lacks it. */
export const jq: Capability = {
  id: "jq",
  description: "jq, the command-line JSON processor",
  preparesRunner: true,
  async missing(context) {
    return await succeeds(execOf(context), onPath("jq"))
      ? undefined
      : "jq is not on the path";
  },
  async open(context) {
    if (!context.dryRun) {
      await apt(execOf(context), ["jq"], [onPath("jq")]);
    }
    return exported({});
  },
};

/** The kernel setting with which AppArmor restricts user namespaces. */
const USERNS_SYSCTL = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";

/**
 * Whether AppArmor restricts the user namespace on this machine. Asked of
 * the machine rather than of the filesystem directly, so that an image with
 * the knob and an image without it are the same question with two answers
 * rather than two code paths only one machine can reach.
 */
async function restrictsUserNamespace(
  context: Pick<CapabilityContext, "exec" | "report">,
): Promise<boolean> {
  return !await succeeds(execOf(context), [
    "sh",
    "-c",
    `test ! -e ${USERNS_SYSCTL} || test "$(cat ${USERNS_SYSCTL})" = 0`,
  ]);
}

/**
 * A sandboxed browser such as Chrome runs in a user namespace, which
 * Ubuntu's AppArmor profile denies to unprivileged processes. Relaxing it is
 * the whole of what a browser test needs from the machine.
 */
export const browser: Capability = {
  id: "browser",
  description: "the AppArmor relaxation a sandboxed browser needs",
  preparesRunner: true,
  async missing(context) {
    return await restrictsUserNamespace(context)
      ? "AppArmor restricts the user namespace a sandboxed browser needs"
      : undefined;
  },
  async open(context) {
    if (!context.dryRun && await restrictsUserNamespace(context)) {
      await execOf(context)("sh", [
        "-c",
        `printf '0\\n' | sudo tee ${USERNS_SYSCTL} >/dev/null`,
      ]);
    }
    return exported({});
  },
};

/** Whether the checkout at `context.root` is shallow. */
async function isShallow(
  context: Pick<CapabilityContext, "root" | "exec" | "report">,
): Promise<boolean> {
  const answer = await execOf(context)("git", [
    "rev-parse",
    "--is-shallow-repository",
  ], { cwd: context.root });
  return answer.trim() === "true";
}

/**
 * A checkout deep enough to diff against a merge base and to replay a
 * recorded vintage. The lane's own checkout is already full depth, so
 * this is a repair for a shallow one rather than the usual path.
 */
export const gitHistory: Capability = {
  id: "git-history",
  description: "an unshallowed checkout",
  preparesRunner: true,
  async missing(context) {
    return await isShallow(context) ? "the checkout is shallow" : undefined;
  },
  async open(context) {
    if (!context.dryRun && await isShallow(context)) {
      await execOf(context)("git", ["fetch", "--unshallow"], {
        cwd: context.root,
      });
    }
    return exported({});
  },
};

/**
 * The names a GitHub token reaches a lane under, and the names a suite
 * that declared one is given it under. The `gh` command line reads
 * `GH_TOKEN`, and GitHub's own tooling reads `GITHUB_TOKEN`, so both names
 * are taken out of the lane and both are exported to a suite that asked.
 */
const GITHUB_TOKEN_VARIABLES = ["GITHUB_TOKEN", "GH_TOKEN"] as const;

/**
 * Takes the GitHub token out of this process and answers with it.
 *
 * A child process inherits what its parent holds, so a token left in the
 * lane's own environment reaches every test in the lane whether or not
 * its suite asked for one. Taking it out is what makes the declaration
 * mean something.
 *
 * It leaves this process rather than being filtered out of each child's
 * environment, because everything the lane spawns reads the environment
 * from here: the batches through `runInvocation`, the capability setup
 * commands, and the `git` calls that read the diff. One take covers
 * them, and covers whatever spawns next.
 *
 * Where the lane was handed a token under more than one name, the first
 * of the names above wins. Answers with nothing where it was handed
 * none, which is the state on a workstation and in a job whose workflow
 * passes none.
 */
export function takeGithubToken(): string | undefined {
  let token: string | undefined;
  for (const name of GITHUB_TOKEN_VARIABLES) {
    const value = Deno.env.get(name);
    Deno.env.delete(name);
    if (token === undefined && value !== undefined && value.length > 0) {
      token = value;
    }
  }
  return token;
}

/**
 * A token for the GitHub API, handed to the suites that ask the service a
 * question and to no others.
 *
 * Sixty requests an hour is what the service allows a caller with no
 * token, shared across everything else reaching it from that address, so a
 * suite that asks it anything needs one.
 *
 * What it exports is the token the lane took out of its own environment
 * before it opened anything, handed back here.
 */
export const githubApi: Capability = {
  id: "github-api",
  description: "a token for the GitHub API",
  open(context) {
    const token = context.githubToken;
    return Promise.resolve(exported(
      token === undefined ? {} : Object.fromEntries(
        GITHUB_TOKEN_VARIABLES.map((name) => [name, token]),
      ),
    ));
  },
};

/** The capabilities any repository can register beside its own. */
export const COMMON_CAPABILITIES: readonly Capability[] = [
  deno,
  jq,
  browser,
  gitHistory,
  githubApi,
];

/**
 * How much of a capability's log a report carries. A server's log is mostly
 * one line per request, so a whole one would bury the report it sits in; the
 * end of it is where a run that went wrong says so.
 */
export const CAPABILITY_LOG_TAIL_LINES = 200;

/**
 * The end of the log at `at`, under a line saying how much was left out, or
 * one line saying why it could not be read.
 *
 * Never throws. Every caller is reporting something that has already gone
 * wrong, and a report that threw would replace the failure it was written for.
 */
export async function logTail(
  at: string,
  read: (path: string) => Promise<string> = Deno.readTextFile,
): Promise<string> {
  let contents: string;
  try {
    contents = await read(at);
  } catch (error) {
    return `  (unreadable: ${error})`;
  }
  const lines = contents.split("\n");
  // A trailing newline ends the last line rather than starting another.
  if (lines.at(-1) === "") lines.pop();
  const tail = lines.slice(-CAPABILITY_LOG_TAIL_LINES);
  const dropped = lines.length - tail.length;
  return [
    `  last ${tail.length} of ${lines.length} line(s)${
      dropped > 0 ? `; ${dropped} earlier dropped` : ""
    }`,
    ...tail.map((line) => clipped(line)),
  ].join("\n");
}

/** How a process ended, in words. */
export function exitOf(status: Deno.CommandStatus): string {
  return status.signal === null
    ? `exited with code ${status.code}`
    : `was killed by ${status.signal}`;
}

/**
 * The capabilities of `registry` a set of requests comes to, in the order
 * they open. A capability built on another appears after it, and each
 * appears once however many suites asked for it.
 */
export function resolveCapabilities(
  requested: Iterable<string>,
  registry: ReadonlyMap<string, Capability>,
): string[] {
  const order: string[] = [];
  const placed = new Set<string>();
  const visiting = new Set<string>();
  const visit = (id: string): void => {
    if (placed.has(id)) return;
    const capability = registry.get(id);
    if (capability === undefined) {
      throw new Error(`no such capability: ${id}`);
    }
    if (visiting.has(id)) {
      throw new Error(`capability ${id} is built on itself`);
    }
    visiting.add(id);
    for (const need of capability.needs ?? []) visit(need);
    visiting.delete(id);
    placed.add(id);
    order.push(id);
  };
  // Sorted first, so the same set opens in the same order whatever order
  // the batches were planned in.
  for (const id of [...requested].sort()) visit(id);
  return order;
}

/** What opening a set of capabilities produced. */
export interface OpenedCapabilities {
  /**
   * The environment the capabilities a suite asked for export, merged in
   * the order they opened.
   *
   * Two capabilities may export the same name and mean different things
   * by it, as two servers each exporting the address it listens on do. A
   * suite is given only what the capabilities it asked for export, so a
   * batch never reaches the server it did not name.
   */
  envFor(requested: Iterable<string>): Record<string, string>;

  /** Seconds each capability's setup took, in the order they opened. */
  timings: Array<{ capability: string; seconds: number }>;

  /** Every log the opened capabilities named, in the order they opened. */
  logs: Array<{ capability: string; path: string }>;

  /** Each opened capability's `incomparable`, in the order they opened. */
  incomparable: Array<{ capability: string; why: string }>;

  /**
   * Why each of the capabilities `requested` or built under them did not open,
   * which is never anything without `partial`.
   */
  refusalsFor(
    requested: Iterable<string>,
  ): Array<{ capability: string; why: string }>;

  /**
   * Closes them all, in the reverse of the order they opened. Settles once
   * every one has closed, and rejects naming each that failed to.
   */
  close(): Promise<void>;
}

/**
 * Opens every capability of `registry` the requests come to, once each,
 * and measures what each took. The measurements are what the publisher
 * fits `setupCost` from, so they are the point of this returning anything
 * beyond the environment.
 *
 * One that fails to open closes those already open and throws, unless
 * `partial` is set. Then it is recorded with why, as is any built on it, and
 * the rest still open, so that a caller can go on with whatever needs none of
 * them.
 */
export async function openCapabilities(
  requested: Iterable<string>,
  context: CapabilityContext,
  registry: ReadonlyMap<string, Capability>,
  { partial = false }: { partial?: boolean } = {},
): Promise<OpenedCapabilities> {
  const exported = new Map<string, Record<string, string>>();
  const timings: Array<{ capability: string; seconds: number }> = [];
  const logs: Array<{ capability: string; path: string }> = [];
  const incomparable: Array<{ capability: string; why: string }> = [];
  const opened: Array<{ id: string; open: OpenCapability }> = [];
  const refused = new Map<string, string>();
  const refuse = (id: string, why: string): void => {
    refused.set(id, why);
    context.report?.(`ci-lane: could not open ${id}: ${why}`);
  };
  // One that fails to close does not keep the rest open.
  const close = async (): Promise<void> => {
    const failures: string[] = [];
    for (const { id, open } of opened.reverse()) {
      try {
        await open.close();
      } catch (error) {
        failures.push(`${id} failed to close: ${describeFailure(error)}`);
      }
    }
    opened.length = 0;
    if (failures.length > 0) {
      throw new Error(failures.join("\n"));
    }
  };
  try {
    for (const id of resolveCapabilities(requested, registry)) {
      const capability = registry.get(id)!;
      const under = capability.needs?.find((need) => refused.has(need));
      if (under !== undefined) {
        refuse(id, `it is built on ${under}, which did not open`);
        continue;
      }
      context.report?.(`ci-lane: opening ${id}: ${capability.description}`);
      const startedAt = performance.now();
      let open: OpenCapability;
      try {
        open = await capability.open(context);
      } catch (error) {
        if (!partial) throw error;
        refuse(id, describeFailure(error));
        continue;
      }
      opened.push({ id, open });
      exported.set(id, open.env);
      const seconds = (performance.now() - startedAt) / 1000;
      timings.push({ capability: id, seconds });
      context.report?.(`ci-lane: opened ${id} in ${seconds.toFixed(1)}s`);
      for (const log of open.logs ?? []) {
        logs.push({ capability: id, path: log });
      }
      if (open.incomparable !== undefined) {
        incomparable.push({ capability: id, why: open.incomparable });
      }
    }
  } catch (error) {
    try {
      await close();
    } catch (closing) {
      throw new Error(
        `${describeFailure(error)}\n${describeFailure(closing)}`,
        { cause: error },
      );
    }
    throw error;
  }
  return {
    envFor: (requested) => {
      const env: Record<string, string> = {};
      // Resolved rather than taken as given, so that a suite naming a
      // capability gets what the capabilities under it export too.
      const ids = resolveCapabilities(requested, registry);
      for (const id of ids) Object.assign(env, exported.get(id) ?? {});
      const paths = ids.flatMap((id) => {
        const exportedPath = exported.get(id)?.PATH;
        return exportedPath === undefined ? [] : [exportedPath];
      });
      if (paths.length > 0) env.PATH = mergedPath(paths);
      return env;
    },
    timings,
    logs,
    incomparable,
    refusalsFor: (requested) =>
      resolveCapabilities(requested, registry).flatMap((capability) => {
        const why = refused.get(capability);
        return why === undefined ? [] : [{ capability, why }];
      }),
    close,
  };
}
