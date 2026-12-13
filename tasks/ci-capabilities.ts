/** This repository's capability registry. */

import { exists } from "@std/fs";
import * as path from "@std/path";
import {
  apt,
  type Capability,
  type CapabilityContext,
  COMMON_CAPABILITIES,
  execOf,
  exitOf,
  exported,
  logTail,
  onPath,
  type OpenCapability,
  platform,
  spawnOf,
  succeeds,
} from "@commonfabric/ci/capabilities";
import {
  darwinLibfusePaths,
  LINUX_LIBFUSE_PATHS,
} from "@commonfabric/fuse/library-paths";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  awaitReadyMarker,
  BACKGROUND_LOG_ENV,
} from "../runtime/toolshed/background.ts";
import { type BinaryName, BUILD_HOST_VARIABLES } from "./build-binaries.ts";
import {
  SERVER_EXECUTION_POSTURE_VARIABLES,
  serverExecutionCiLane,
  type ServerExecutionCiRole,
  verifyServerExecutionPosture,
} from "./server-execution-ci.ts";

/** A capability of this repository, which may build a binary a lane keeps. */
export interface LabsCapability extends Capability {
  /** The binary it builds where `BINARY_CACHE_DIR` holds none. */
  builds?: CachedBinaryName;

  /**
   * Whether what it opens shares the checkout with its owner's own work, as
   * the local development stack does: its servers keep their logs and their
   * store in the checkout, where the owner's own servers keep theirs. A run
   * on a workstation runs no suite needing one.
   */
  sharesCheckout?: true;
}

/**
 * What a lane keeps between runs, relative to the repository root. The
 * lane's workflow restores and saves each part of it with a cache step of
 * its own, so everything a lane wants restored has to sit at a path one
 * of those steps names, and it has to outlive the lane: a directory the
 * lane made for itself would be empty on every run, and everything in it
 * would be built again.
 */
export const CACHE_DIR = ".ci-cache";

/**
 * Where a built binary is kept, inside that directory. The workflow
 * caches each binary in it with a step of its own, under an exact key
 * naming what that binary is built from and no restore prefix, because a
 * lane uses a binary it finds without asking what it was built from.
 */
export const BINARY_CACHE_DIR = `${CACHE_DIR}/binaries`;

/**
 * Where the pattern compile byte cache is kept, inside that directory.
 * The workflow caches the file's directory with one step, under a key
 * naming the compiler fingerprint, the lane and the pattern sources, and
 * restores from the prefix naming the fingerprint alone, because a
 * compiled pattern is reused only where its source is unchanged.
 */
export const COMPILE_CACHE_FILE = `${CACHE_DIR}/compile/lane.json`;

/** The name of a binary a lane keeps in `BINARY_CACHE_DIR`. */
export type CachedBinaryName = `toolshed-baked-${ServerExecutionCiRole}`;

/** How a lane builds one binary it keeps in `BINARY_CACHE_DIR`. */
export interface CachedBinary {
  /** The binary `deno task build-binaries` is asked for. */
  build: BinaryName;

  /**
   * The environment variables the build is given besides the host ones.
   * Every other variable is unset, whatever the lane's own environment
   * holds.
   */
  bakes: Record<string, string>;
}

/**
 * Every binary a lane keeps in `BINARY_CACHE_DIR`, and how each is built. A
 * binary is made from the variables its build sets as much as from its
 * sources, so the cache key covers this table as well. The Toolshed builds
 * follow whether server execution is on by default, which is the first-party
 * default unless `defaultEnabled` says otherwise.
 *
 * None of them sets `COMMIT_SHA`. A cached binary serves every commit whose
 * sources match those of the commit that built it, so a commit baked into it
 * would be wrong at all the others, and a key covering the commit would never
 * be reused.
 */
export function cachedBinaries(
  defaultEnabled?: boolean,
): Record<CachedBinaryName, CachedBinary> {
  const toolshed = (role: ServerExecutionCiRole): CachedBinary => ({
    build: "toolshed",
    bakes: {
      ...serverExecutionCiLane(role, defaultEnabled).environment,
      // A lane's binary is a test fixture, not a release: it takes the
      // compiler-input fingerprint as its compile-cache version rather than
      // the corpus compile a shipped build pays for.
      CF_COMPILE_CACHE_VERSION: "inputs",
    },
  });
  return {
    "toolshed-baked-default": toolshed("default"),
    "toolshed-baked-opposite": toolshed("opposite"),
  };
}

/** The FUSE headers and tools, installed where the runner lacks them. */
const fuse: Capability = {
  id: "fuse",
  description: "the FUSE headers and tools the CLI's mount suite needs",
  preparesRunner: true,
  async missing(context, os = Deno.build.os) {
    const exec = execOf(context);
    // The paths are the shell's arguments, so none is read as shell syntax.
    const anyOf = (paths: readonly string[]) =>
      succeeds(exec, [
        "sh",
        "-c",
        'for at; do test -e "$at" && exit 0; done; exit 1',
        "sh",
        ...paths,
      ]);
    if (os === "darwin") {
      return await anyOf(darwinLibfusePaths())
        ? undefined
        : "neither FUSE-T nor macFUSE is installed";
    }
    if (!await anyOf(LINUX_LIBFUSE_PATHS)) {
      return "libfuse3 is not where the FUSE bindings look for it";
    }
    if (!await succeeds(exec, onPath("fusermount3"))) {
      return "fusermount3 is not on the path";
    }
    return await succeeds(exec, [
        "sh",
        "-c",
        "test -r /dev/fuse -a -w /dev/fuse",
      ])
      ? undefined
      : "/dev/fuse is not open to this user";
  },
  async open(context) {
    if (!context.dryRun) {
      const exec = execOf(context);
      // `verify-structs.test.ts` compiles against the headers, which come
      // from the development package. `pkg-config --exists fuse3` is the
      // question that names it: it fails where the development package is
      // absent, and it fails where `pkg-config` itself is, which is the
      // other thing this installs. `fusermount3` is what the mount and the
      // unmount run, and its package is the remaining one.
      await apt(
        exec,
        ["pkg-config", "gcc", "libfuse3-dev", "fuse3"],
        [
          onPath("gcc"),
          onPath("fusermount3"),
          ["pkg-config", "--exists", "fuse3"],
        ],
      );
      // The mount itself needs the device, and the runner image leaves it
      // owned by root.
      await exec("sudo", ["chmod", "666", "/dev/fuse"]);
    }
    return exported({});
  },
};

/**
 * The environment a Toolshed at `role` runs under: the ambient environment
 * without the variables the posture check reads, carrying the server-execution
 * define the role names, and carrying none where the role names none.
 *
 * An unset define is a third state rather than a synonym for `false`. It
 * follows the first-party default, which is what the default role's posture
 * check asks for, so that role removes the name rather than setting it.
 */
function serverExecutionEnv(
  role: ServerExecutionCiRole,
): Record<string, string> {
  const env = Deno.env.toObject();
  for (const name of SERVER_EXECUTION_POSTURE_VARIABLES) delete env[name];
  return { ...env, ...serverExecutionCiLane(role).environment };
}

/** How a Toolshed server is started, whichever binary provides it. */
interface ToolshedOptions {
  /** The command that starts it, and where it runs. */
  command: readonly string[];
  cwd: string;

  /**
   * The server-execution arm this server is meant to be serving. A suite
   * reaching a server on the other arm passes and reports that the arm
   * it named works.
   */
  role: ServerExecutionCiRole;

  /**
   * Whether the suites are told the server's own store, rather than one of
   * their own beside it. A suite that reads a server's store through the
   * command line needs the server's. One that starts servers of its own in
   * its test processes needs its own, or two servers would open one store.
   */
  sharesStore: boolean;
}

/**
 * The interval, in milliseconds, between a lane server's metric exports:
 * a week, which no lane outlives.
 */
export const METRIC_EXPORT_INTERVAL_MS = 7 * 24 * 60 * 60 * 1000;

/**
 * Starts a Toolshed server and exports the addresses the suites reach it
 * at.
 *
 * The server is this process's own child, started as the server half of a
 * `--background` launch: it writes its logs to the file the environment
 * names, and writes one line to its standard output once it has bound its
 * port, so there is nothing here to poll and nothing to wait a fixed time
 * for. Being its parent is what lets the close wait for it: closing sends
 * the server SIGTERM and settles once it has exited, so the lane that
 * opened it leaves nothing listening on the port and nothing writing into
 * the work directory.
 */
async function startToolshed(
  context: CapabilityContext,
  options: ToolshedOptions,
): Promise<OpenCapability> {
  // Port zero would leave the suites with no address to reach, so the
  // port is chosen here and the server is told which one to bind.
  const port = context.dryRun ? 8000 : freePort();
  const url = `http://localhost:${port}`;
  // Every name carries the origin with no trailing slash. The shell
  // suites compose a path onto it as `${API_URL}/api/health/stats`, and
  // a slash on both sides is a path the server does not serve.
  const env = {
    API_URL: url,
    MEMORY_URL: url,
    TOOLSHED_URL: url,
    TOOLSHED_PORT: `${port}`,
  };
  // The server keeps its spaces in a store of its own in the lane's work
  // directory, and so do the suites, so none of them opens another's, a
  // developer's own included. A server, and a command that reads a store
  // directly, finds it by these names before any default.
  const store = path.join(context.workDir, `toolshed-${port}`);
  const storeAt = (directory: string) => ({
    MEMORY_DIR: path.toFileUrl(path.join(store, directory) + "/").href,
    DB_PATH: "",
  });
  const storeEnv = storeAt("memory");
  const told = {
    ...env,
    ...(options.sharesStore ? storeEnv : storeAt("suites-memory")),
  };
  if (context.dryRun) return exported(told);
  const [command, ...args] = options.command;
  const logFile = path.join(context.workDir, `toolshed-${port}.log`);
  const server = spawnOf(context)(command!, [...args, `--port=${port}`], {
    cwd: options.cwd,
    // The environment below is the whole of it, so that a name
    // `serverExecutionEnv()` removed is unset rather than inherited.
    clearEnv: true,
    env: {
      ...serverExecutionEnv(options.role),
      CACHE_DIR: path.join(store, "cache"),
      // The server reaches for a gateway and a model key at startup. A
      // test server has neither.
      CFTS_AI_GATEWAY_URL: "",
      CFTS_AI_LLM_ANTHROPIC_API_KEY: "fake",
      // Leak tests read the server's memory after a full collection.
      EXPOSE_GC: "true",
      // A compiled server runs Deno's own OpenTelemetry with metrics on,
      // since `build-binaries` compiles it under `OTEL_DENO`. Each metric
      // export waits for the main thread to observe the isolate's gauges,
      // and `Deno.exit()` waits on its main thread for the exporter to shut
      // down, so an export that falls due while the server's main thread is
      // busy with its own shutdown leaves the process never exiting and the
      // close below waiting on it. An interval longer than any lane means no
      // export falls due.
      OTEL_METRIC_EXPORT_INTERVAL: `${METRIC_EXPORT_INTERVAL_MS}`,
      ...storeEnv,
      ...env,
      [BACKGROUND_LOG_ENV]: logFile,
    },
  });
  // Sends the server SIGTERM unless it has already exited, and returns its
  // exit status once it has.
  const stop = async (): Promise<Deno.CommandStatus> => {
    try {
      server.kill("SIGTERM");
    } catch {
      // It has exited, and its status says how.
    }
    return await server.status;
  };
  try {
    if (!await awaitReadyMarker(server.stdout)) {
      throw new Error(
        `the toolshed server ${exitOf(await stop())} before it bound its port`,
      );
    }
    await verifyServerExecutionPosture(
      options.role,
      url,
      context.fetch ?? fetch,
    );
  } catch (error) {
    await stop();
    // The server's own log is the account of why it failed. Nothing is
    // holding the path at this point -- the capability never opened -- so
    // the log is carried in the throw or it goes with the work directory
    // unread.
    throw new Error(
      `${describeFailure(error)}\ntoolshed log:\n${await logTail(logFile)}`,
      { cause: error },
    );
  }
  return {
    env: told,
    logs: [logFile],
    close: async () => {
      const status = await stop();
      if (!status.success) {
        throw new Error(
          `the toolshed server ${exitOf(status)}; its log is \`${logFile}\``,
        );
      }
    },
  };
}

/**
 * A free TCP port, taken by listening on port zero and closing again. Two
 * servers in one lane must not collide, and a fixed port would collide
 * with whatever the runner image already has listening as well.
 */
function freePort(): number {
  const listener = Deno.listen({ port: 0 });
  const { port } = listener.addr as Deno.NetAddr;
  listener.close();
  return port;
}

/**
 * A Toolshed server run from source. A pull request that downloaded a
 * compiled binary would pay a build job on its critical path and a
 * download in every consumer; the dependency graph is already in the Deno
 * cache the workflow restored, so starting from source costs seconds.
 */
const toolshed: Capability = {
  id: "toolshed",
  description: "a Toolshed server, run from source on an allocated port",
  needs: ["deno"],
  open: (context) =>
    startToolshed(context, {
      command: [Deno.execPath(), "run", "--unstable-otel", "-A", "index.ts"],
      cwd: path.join(context.root, "runtime", "toolshed"),
      role: "default",
      // The shell suites read the server's spaces through `cf inspect`.
      sharesStore: true,
    }),
};

/** The host variables this process's environment holds. */
function hostEnv(): Record<string, string> {
  const env: Record<string, string> = {};
  for (const name of BUILD_HOST_VARIABLES) {
    const value = Deno.env.get(name);
    if (value !== undefined) env[name] = value;
  }
  return env;
}

/**
 * The path of the cached binary `name`, which is built in place when the
 * workflow restored none.
 *
 * The build inherits nothing from this process's environment but the host
 * variables, and is handed the variables `cachedBinaries()` names for it,
 * so a variable the lane's environment happens to hold cannot reach a
 * binary that the cache key does not describe.
 */
async function cachedBinary(
  context: CapabilityContext,
  name: CachedBinaryName,
): Promise<string> {
  const tree = context.buildFrom ?? context.root;
  const binary = path.join(tree, BINARY_CACHE_DIR, name);
  if (context.dryRun) return binary;
  if (!await exists(binary)) {
    const { build, bakes } = cachedBinaries()[name];
    await execOf(context)(Deno.execPath(), ["task", "build-binaries", build], {
      cwd: tree,
      clearEnv: true,
      env: { ...hostEnv(), ...bakes },
    });
    await Deno.mkdir(path.dirname(binary), { recursive: true });
    await Deno.copyFile(path.join(tree, "dist", build), binary);
  }
  await Deno.chmod(binary, 0o755);
  return binary;
}

/**
 * A Toolshed server from a compiled binary, at a stated server-execution
 * role.
 *
 * The browser shell is a bundle baked into the binary, so this is what a
 * suite that drives a browser needs; a server run from source answers the
 * API and serves no shell. The opposite role needs a binary for a second
 * reason — its posture is a compile-time define baked into that same
 * shell.
 *
 * The lane's workflow restores these from the Actions cache before the
 * runner starts; building one here is what happens when that cache
 * missed. That is the slow path — about forty seconds against seventeen
 * for a restore — and it is what the first run after a change to the
 * sources pays.
 */
function bakedToolshed(role: ServerExecutionCiRole): LabsCapability {
  return {
    id: role === "default" ? "toolshed-baked" : "toolshed-baked-opposite",
    description:
      `a Toolshed server with the ${role} posture in its baked shell`,
    needs: ["deno"],
    builds: `toolshed-baked-${role}`,
    async open(context) {
      return await startToolshed(context, {
        command: [await cachedBinary(context, `toolshed-baked-${role}`)],
        cwd: context.root,
        role,
        // Its integration tests start servers of their own in their test
        // processes, which read where to keep their spaces from these names.
        sharesStore: false,
      });
    },
  };
}

/**
 * The `cf` command line by name. `bin/cf` runs from source and works out
 * which checkout it belongs to, so putting the directory on the path is
 * the whole of it — no binary to build and nothing to download.
 */
const cf: Capability = {
  id: "cf",
  description: "the cf command line on the path, run from source",
  needs: ["deno"],
  open(context) {
    const bin = path.join(context.root, "bin");
    return Promise.resolve(exported({
      PATH: `${bin}${path.DELIMITER}${Deno.env.get("PATH") ?? ""}`,
      CF_LABS_ROOT: context.root,
    }));
  },
};

/**
 * The whole local development stack, brought up the way somebody working
 * on the repository brings it up. The reload suite needs this rather than
 * `toolshed`: its own task starts the stack, so a lane that had opened a
 * Toolshed server would have paid for the wrong thing and still failed.
 */
const localDevServers: LabsCapability = {
  id: "local-dev-servers",
  description: "the local development stack on an allocated port offset",
  needs: ["deno"],
  sharesCheckout: true,
  // `deno task integration patterns-reload` brings the stack up and takes
  // it down around its own run. Declaring the capability is what keeps
  // that suite from being packed beside one that opened a Toolshed
  // server, which is a different server on a different port.
  open: () => Promise.resolve(exported({})),
};

/**
 * The byte cache that lets an unchanged pattern reuse the last run's
 * emitted bytes. The workflow's cache action puts the file in place; this
 * points the compiler at it and gives it somewhere to write when the
 * action found nothing.
 */
const compileCache: Capability = {
  id: "compile-cache",
  description: "the pattern compile byte cache",
  async open(context) {
    const file = path.join(context.root, COMPILE_CACHE_FILE);
    const env = { CF_COMPILE_CACHE_FILE: file };
    if (context.dryRun) return exported(env);
    // Asked before any batch runs, because the first pattern a batch
    // compiles writes the file whatever the cache held. A cold cache
    // compiles every pattern from scratch, which runs compile branches a
    // warm run never reaches, so it moves the repository-wide figure the
    // pattern suites contribute to.
    const restored = await exists(file);
    await Deno.mkdir(path.dirname(file), { recursive: true });
    return restored
      ? exported(env)
      : { ...exported(env), incomparable: "cold" };
  },
};

/**
 * The platform every suite of this repository runs on: the Linux runners
 * the lanes' job names, every one of whose suites runs whole on every push.
 */
export const LINUX = "linux";

/**
 * Every capability a suite of this repository may name, by name: the
 * common ones, and this repository's own.
 */
export const CAPABILITIES: ReadonlyMap<string, LabsCapability> = new Map(
  [
    ...COMMON_CAPABILITIES,
    platform(LINUX, "a Linux runner", "every-push"),
    fuse,
    toolshed,
    bakedToolshed("default"),
    bakedToolshed("opposite"),
    cf,
    localDevServers,
    compileCache,
  ].map((capability) => [capability.id, capability]),
);
