/** Mounts a signed deployment through the row client. */
import { parseArgs } from "@std/cli/parse-args";

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import { buildMountFuseArgs } from "./mount-options.ts";
import { registerFuseOperations } from "./operations.ts";
import {
  type FusePlatform,
  getPlatform,
  type LoadedFuse,
  type MountHandle,
} from "./platform.ts";
import { rowHandlers, selectRowMount } from "./row-mount/mod.ts";
const encoder = new TextEncoder();

type SupervisorStatusState =
  | "starting"
  | "mounted"
  | "failed"
  | "exiting"
  | "exited";

export interface SupervisorStatusWriterOptions {
  statusPath: string;
  pid: number;
  mountpoint: string;
  startedAt: string;
  now?: () => string;
  writeTextFile?: (path: string, data: string) => Promise<void>;
  rename?: (from: string, to: string) => Promise<void>;
  remove?: (path: string) => Promise<void>;
}

export type SupervisorStatusWriter = (
  state: SupervisorStatusState,
  extra?: Record<string, unknown>,
) => Promise<void>;

/**
 * Build the function that writes the daemon's supervisor state to its status
 * file, which whatever started the daemon names with `--supervisor-status` and
 * can read at any time.
 *
 * The states form a lifecycle, and the calls announcing them come from places
 * that do not coordinate: the startup path, the readiness report, the heartbeat
 * and the signal handler. Two properties keep a concurrent reader from ever
 * seeing a wrong file. Each write replaces the file by writing a scratch file
 * and renaming it over the target, so a reader woken mid-write sees a complete
 * document rather than a truncated one. And the writes are serialized through a
 * queue, so the file ends on the state of the most recent call: renames issued
 * concurrently could otherwise complete in either order and let a heartbeat
 * still in flight replace a terminal state, leaving the file claiming a mount
 * that has already gone.
 */
export function createSupervisorStatusWriter(
  options: SupervisorStatusWriterOptions,
): SupervisorStatusWriter {
  const writeTextFile = options.writeTextFile ?? Deno.writeTextFile;
  const rename = options.rename ?? Deno.rename;
  const remove = options.remove ?? Deno.remove;
  const now = options.now ?? (() => new Date().toISOString());
  let queue: Promise<void> = Promise.resolve();
  let writes = 0;

  const publish = async (document: string): Promise<void> => {
    // The scratch name carries the PID and a counter, so a daemon left over
    // from an earlier mount at this path cannot share it.
    const pendingPath = `${options.statusPath}.${options.pid}.${writes++}.tmp`;
    try {
      await writeTextFile(pendingPath, document);
      await rename(pendingPath, options.statusPath);
    } catch (error) {
      await remove(pendingPath).catch(() => undefined);
      throw error;
    }
  };

  return (state, extra = {}) => {
    // Built at call time, so `updatedAt` records when the state was reached
    // rather than when its turn in the queue came up.
    const document = JSON.stringify(
      {
        state,
        pid: options.pid,
        mountpoint: options.mountpoint,
        startedAt: options.startedAt,
        updatedAt: now(),
        ...extra,
      },
      null,
      2,
    );
    const write = queue.then(() => publish(document));
    // A failed write must neither stop later states from being published nor
    // surface through the queue as an unhandled rejection. The caller still
    // sees the failure through the promise returned here.
    queue = write.catch(() => undefined);
    return write;
  };
}

/**
 * Report a supervisor state to both sinks. `write` records it in the status file
 * that `--supervisor-status` names; `publish` announces it on standard output,
 * the readiness channel that the process which started the daemon can block on.
 * The announcement goes out in a `finally`, so a failed status write cannot
 * strand a parent waiting on the channel, and the write's error still reaches
 * the caller.
 */
export async function announceSupervisorState(
  write: SupervisorStatusWriter,
  publish: SupervisorStatusWriter,
  state: SupervisorStatusState,
  extra: Record<string, unknown> = {},
): Promise<void> {
  try {
    await write(state, extra);
  } finally {
    await publish(state, extra);
  }
}

export async function writeFailedSupervisorStartupStatus(
  error: unknown,
  writeSupervisorStatus: (
    state: "failed",
    extra?: Record<string, unknown>,
  ) => Promise<void>,
): Promise<void> {
  console.error(String(error));
  await writeSupervisorStatus("failed", { error: String(error) }).catch(() => {
    // Best effort; startup failure is already being reported by process exit.
  });
}

/** What `main()` takes from the process it runs in. */
export interface MainHost {
  /** Loads the FUSE bindings for the operating system. */
  getPlatform(): Promise<FusePlatform>;

  /** Opens the row filesystem for one authenticated session. */
  openMount(
    ...args: Parameters<typeof selectRowMount>
  ): Promise<Parameters<typeof rowHandlers>[0] | undefined>;

  /** Ends the process with `code`. */
  exit(code: number): never;

  /**
   * Where the daemon announces its supervisor states to the process that
   * started it.
   */
  stdout: { write(bytes: Uint8Array): Promise<number> };

  /**
   * Calls `beat` every `ms` milliseconds until `clearInterval` is given the id
   * this returns.
   */
  setInterval(beat: () => unknown, ms: number): number;

  /** Stops the calls a `setInterval` started; does nothing for `undefined`. */
  clearInterval(id: number | undefined): void;

  /** Calls `handler` each time the process receives `signal`. */
  addSignalListener(signal: Deno.Signal, handler: () => void): void;

  /** Stops the calls an `addSignalListener` started. */
  removeSignalListener(signal: Deno.Signal, handler: () => void): void;
}

/** The process that the daemon runs in. */
export const PROCESS_HOST: MainHost = {
  getPlatform: () => getPlatform(),
  openMount: selectRowMount,
  exit: (code) => Deno.exit(code),
  stdout: Deno.stdout,
  setInterval,
  clearInterval,
  addSignalListener: Deno.addSignalListener,
  removeSignalListener: Deno.removeSignalListener,
};

/**
 * Writes each line logged through `console.log`, `console.error` and
 * `console.warn` to `log` until the returned value is disposed, and passes it
 * on to the console as well when `echo` is set. A line `log` cannot take is
 * dropped from it.
 */
export function teeConsoleToLog(
  log: { writeSync(data: Uint8Array): number },
  echo: boolean,
): Disposable {
  const restore = new DisposableStack();
  for (const name of ["log", "error", "warn"] as const) {
    const original = console[name];
    restore.defer(() => {
      console[name] = original;
    });
    console[name] = (...args: unknown[]) => {
      try {
        log.writeSync(encoder.encode(args.map(String).join(" ") + "\n"));
      } catch {
        // Ignore write errors (disk full, etc.)
      }
      if (echo) original.call(console, ...args);
    };
  }
  return restore;
}

/**
 * Logs errors that escape the daemon instead of letting them end it, until
 * the returned value is disposed.
 */
export function logEscapedErrors(): Disposable {
  const logUnhandledRejection = (e: PromiseRejectionEvent) => {
    console.error("[FUSE] Unhandled promise rejection:", e.reason);
    e.preventDefault();
  };
  const logUncaughtError = (e: ErrorEvent) => {
    console.error("[FUSE] Uncaught error:", e.error ?? e.message);
    e.preventDefault();
  };
  globalThis.addEventListener("unhandledrejection", logUnhandledRejection);
  globalThis.addEventListener("error", logUncaughtError);
  return {
    [Symbol.dispose]() {
      globalThis.removeEventListener(
        "unhandledrejection",
        logUnhandledRejection,
      );
      globalThis.removeEventListener("error", logUncaughtError);
    },
  };
}

/**
 * Runs the FUSE daemon: mounts the filesystem at the mountpoint `argv` names
 * and serves it until the session ends. Whatever it installs in the process,
 * such as listeners and a console redirected to a log file, it removes before
 * it returns.
 */
export async function main(
  argv: string[] = Deno.args,
  host: MainHost = PROCESS_HOST,
) {
  using cleanup = new DisposableStack();

  const args = parseArgs(argv, {
    string: [
      "api-url",
      "space",
      "identity",
      "row-deployment",
      "read-bound",
      "row-delegation",
      "row-journal",
      "log-file",
      "supervisor-status",
    ],
    boolean: ["allow-other"],
    collect: ["space"],
    default: {
      "api-url": Deno.env.get("CF_API_URL") ?? "",
      space: [] as string[],
      identity: Deno.env.get("CF_IDENTITY") ?? "",
      "log-file": "",
      "supervisor-status": "",
      "allow-other": false,
    },
  });

  // Redirect (or tee) console output to a log file.
  // Background mounts: replace console entirely (no TTY).
  // Foreground mounts: tee to both log file and original stderr (TTY present).
  const logFilePath = args["log-file"] as string;
  if (logFilePath) {
    const logFile = cleanup.use(
      await Deno.open(logFilePath, { create: true, append: true }),
    );
    cleanup.use(teeConsoleToLog(logFile, Deno.stderr.isTerminal()));
  }

  const mountpoint = args._[0] as string;
  if (!mountpoint) {
    console.error(
      "Usage: mod.ts <mountpoint> --api-url URL [--space DID ...] --identity PATH --row-deployment DID [--read-bound public|DID,...] [--row-delegation FILE] [--row-journal DIR]",
    );
    host.exit(1);
  }
  const supervisorStatusPath = String(args["supervisor-status"] ?? "");
  const supervisorStatusStartedAt = new Date().toISOString();
  // The status file holds the daemon's latest state for the process that
  // started it. The heartbeat refreshes it; a reader may open it at any time.
  // The writer keeps each read whole and the states in order — see
  // createSupervisorStatusWriter.
  const writeSupervisorStatus: SupervisorStatusWriter = supervisorStatusPath
    ? createSupervisorStatusWriter({
      statusPath: supervisorStatusPath,
      pid: Deno.pid,
      mountpoint,
      startedAt: supervisorStatusStartedAt,
    })
    : () => Promise.resolve();
  // A background mount's parent holds the read end of this process's stdout and
  // blocks on it, so one line here wakes it on the transition itself. Only the
  // states a starting mount can settle on are published; the heartbeat stays out
  // of the channel. A parent that has already exited leaves no reader, which
  // makes the write fail rather than the mount.
  async function publishSupervisorState(
    state: SupervisorStatusState,
    extra: Record<string, unknown> = {},
  ): Promise<void> {
    if (!supervisorStatusPath) return;
    const line = `${
      JSON.stringify({
        state,
        pid: Deno.pid,
        mountpoint,
        startedAt: supervisorStatusStartedAt,
        updatedAt: new Date().toISOString(),
        ...extra,
      })
    }\n`;
    const bytes = new TextEncoder().encode(line);
    try {
      for (let written = 0; written < bytes.length;) {
        written += await host.stdout.write(bytes.subarray(written));
      }
    } catch {
      // No reader: the mount continues unobserved.
    }
  }
  // Record the state in the status file, then announce it on the pipe. See
  // announceSupervisorState for why the announcement runs even when the record
  // fails.
  const reportSupervisorState = (
    state: SupervisorStatusState,
    extra: Record<string, unknown> = {},
  ): Promise<void> =>
    announceSupervisorState(
      writeSupervisorStatus,
      publishSupervisorState,
      state,
      extra,
    );

  /**
   * Report a startup failure and stop.
   *
   * The message goes to stderr and, when `--supervisor-status` is given, to the
   * status file and the readiness channel, for a parent process that waits on
   * the channel and does not read stderr.
   */
  const failStartup = async (message: string): Promise<never> => {
    await writeFailedSupervisorStartupStatus(
      `[FUSE] ${message}`,
      reportSupervisorState,
    );
    return host.exit(1);
  };

  try {
    await writeSupervisorStatus("starting");
  } catch (error) {
    console.error(`[FUSE] Unable to write supervisor status: ${error}`);
    host.exit(1);
  }
  let platform: FusePlatform;
  let fuse: LoadedFuse;
  try {
    // Ensure mountpoint exists
    try {
      Deno.statSync(mountpoint);
    } catch {
      Deno.mkdirSync(mountpoint, { recursive: true });
    }

    // Open libfuse via platform abstraction
    platform = await host.getPlatform();
    fuse = platform.openFuse();
  } catch (e) {
    return await failStartup(describeFailure(e));
  }
  if (args["allow-other"]) {
    return await failStartup("A row mount belongs to one principal");
  }
  if (!args["api-url"] || !args["row-deployment"] || !args.identity) {
    return await failStartup(
      "A mount requires --api-url, --row-deployment and --identity",
    );
  }
  const row = await host.openMount(
    args["api-url"],
    args.identity,
    args.space as string[],
    args["row-deployment"],
    args["read-bound"],
    args["row-delegation"],
    args["row-journal"],
  ).catch((error) => failStartup(describeFailure(error)));
  if (!row) return await failStartup("Expected a row server");
  cleanup.defer(() => row.close());

  // Mount
  const fuseArgs = buildMountFuseArgs({
    os: Deno.build.os,
    provider: fuse.provider,
    allowOther: false,
    cfcWritebackXattrs: true,
    noattrcache: true,
  });
  if (fuse.provider === "fuse-t" && !fuseArgs.includes("namedattr")) {
    fuseArgs.push("-o", "namedattr");
  }
  const { argsBuf, argv: _argv, encodedArgs: _ea } = platform.createFuseArgs(
    fuseArgs,
  );

  const mountpointBuf = encoder.encode(mountpoint + "\0");

  const operations = rowHandlers(row, platform, fuse.symbols);
  const registered = registerFuseOperations(platform, operations, true);
  cleanup.defer(() => registered.close());

  let handle: MountHandle;
  try {
    handle = fuse.mount(
      mountpointBuf,
      argsBuf,
      registered.table,
      BigInt(platform.OPS_SIZE),
    );
  } catch (e) {
    return await failStartup(describeFailure(e));
  }

  let unmounting = false;

  // Cleanup on signal
  function unmount() {
    if (unmounting) return;
    unmounting = true;
    console.log("\nUnmounting...");
    writeSupervisorStatus("exiting").catch(() => undefined);
    fuse.unmount(handle, mountpointBuf);
  }

  host.addSignalListener("SIGINT", unmount);
  host.addSignalListener("SIGTERM", unmount);
  cleanup.defer(() => {
    host.removeSignalListener("SIGINT", unmount);
    host.removeSignalListener("SIGTERM", unmount);
  });

  // Run FUSE event loop (nonblocking: true → returns Promise)
  const sessionLoop = fuse.symbols.fuse_session_loop(handle.session);

  // Readiness is reported here rather than earlier: the session loop is
  // dispatched and the signal handlers are installed, so a caller that has seen
  // `mounted` has a kernel mount that serves requests and unmounts cleanly on
  // SIGTERM. Because the announcement carries that, the caller needs no timed
  // confirmation after it. The guard skips the announcement when a signal has
  // already begun tearing the mount down; a signal that lands during the
  // announcement itself still publishes it, but that mount then unmounts
  // through the handler installed above.
  if (!unmounting) {
    await reportSupervisorState("mounted").catch((error) => {
      console.warn(
        `[FUSE] Unable to write mounted supervisor status: ${error}`,
      );
    });
  }
  const supervisorHeartbeat = supervisorStatusPath
    ? host.setInterval(() => {
      if (unmounting) return;
      return writeSupervisorStatus("mounted").catch(() => undefined);
    }, 1_000)
    : undefined;

  console.log(`Mounted at ${mountpoint}`);
  console.log("Press Ctrl+C to unmount");

  const result = await sessionLoop;
  console.log(`FUSE loop exited (code ${result})`);
  host.clearInterval(supervisorHeartbeat);
  await writeSupervisorStatus("exited", { exitCode: result }).catch(() => {
    // Best effort during shutdown.
  });

  await operations.shutdown();

  // Final cleanup
  fuse.cleanup(handle, mountpointBuf, unmounting);
  console.log("Cleaned up.");
}

/**
 * Runs the daemon as this process: {@link main}, with the errors that escape
 * it logged for the life of the process, including whatever settles after
 * `main()` returns.
 */
async function runProcess(): Promise<void> {
  logEscapedErrors();
  await main();
}

if (import.meta.main) await runProcess();
