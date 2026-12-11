/**
 * The runtime factory an `ExecutorHost` builds its per-space serving runtimes
 * with: a runtime over a loopback storage manager on the memory server,
 * reached in-process or over transports from the thread that holds it,
 * signing its session opens as the service identity, in the serving posture.
 * It is the one construction of a serving runtime, so a test that builds its
 * host with it serves its spaces the way a deployment does.
 */

import {
  parseSeededSpaceHosts,
  type SeededSpaceHosts,
} from "./seeded-space-hosts.ts";
import type { MemorySpace, Signer } from "@commonfabric/memory/interface";
import type { ClientBuild } from "@commonfabric/memory/v2/client-info";
import {
  type CompileClaims,
  CompileTurns,
} from "../harness/compile-interleave.ts";
import type { ModuleCompiler } from "../harness/module-compile.ts";
import {
  type ExperimentalOptions,
  type ModuleByteCache,
  Runtime,
  type RuntimeFetch,
} from "../runtime.ts";
import type { ExecutorHostOptions } from "./host.ts";
import {
  type LoopbackPlane,
  LoopbackStorageManager,
} from "./loopback-storage.ts";
import type { RunBeacon } from "./run-beacon.ts";

/**
 * The flags a serving runtime runs regardless of the flags it is otherwise
 * given. A server that publishes its posture adds these on top of the base,
 * because the serving runtimes are the ones doing a serving deployment's
 * work.
 */
export const SERVING_RUNTIME_EXPERIMENTAL = {
  serverExecution: true,
} as const satisfies ExperimentalOptions;

/** What {@link servingRuntimeFactory} builds each serving runtime from. */
export type ServingRuntimeFactoryOptions = {
  /** Application and loaded labs build reported by each serving runtime. */
  clientBuild?: ClientBuild;

  /**
   * The co-hosted memory server the loopback storage plane connects to, or
   * the transports that reach it from another thread.
   */
  server: LoopbackPlane;

  /** Signs the serving sessions' `session.open`; the host's service identity. */
  identity: Signer;

  /**
   * The spaces at a host the launch names, each with that host
   * (`SERVER_EXECUTION_SPACE_HOSTS`), which every serving runtime's storage
   * manager seeds its `spaceHostMap` with (serving-loop.md §2, "A space at a
   * host the launch names"). The factory holds each entry to the setting's
   * own rules (`parseSeededSpaceHosts()`), since the runtime signs its
   * sessions there with its own key.
   */
  spaceHostMap?: SeededSpaceHosts;

  /** The patterns and compile base, the serving runtimes' `apiUrl`. */
  apiUrl: URL;

  /**
   * The outbound `fetch` each serving runtime uses for its source loads and
   * network builtins. Toolshed passes one that sends requests addressed to
   * `apiUrl`, its public origin, to its own listener (`API_INTERNAL_URL`);
   * `apiUrl` itself stays the public origin, since it is also what the
   * runtime records as a space's host and compares origins against. Unset,
   * the platform fetch.
   */
  fetch?: RuntimeFetch;

  /**
   * Experimental flags for the serving runtimes, with
   * {@link SERVING_RUNTIME_EXPERIMENTAL} applied on top.
   */
  experimental?: ExperimentalOptions;

  /**
   * A cache of compiled module bytes every serving runtime the factory builds
   * shares, so the root pattern a space's activation compiles is transformed
   * and emitted once per process rather than once per space. Absent, each
   * runtime compiles from its space's storage closure alone.
   */
  moduleByteCache?: ModuleByteCache;

  /**
   * The turns at a cold compile the serving runtimes take with whatever else
   * shares {@link moduleByteCache}: for a cache on disk, the other realms and
   * processes that use it. Absent, the factory's runtimes take turns among
   * themselves. Unused without a byte cache.
   */
  compileClaims?: CompileClaims;

  /**
   * Where every serving runtime the factory builds runs the type-check,
   * transform and emit step of its compiles: a compile worker, which keeps
   * that step and its heap off the thread the serving loop runs on. Absent,
   * each runtime compiles on that thread.
   */
  moduleCompiler?: ModuleCompiler;

  /**
   * The run beacon of the serving worker the factory's runtimes run in, which
   * each runtime's scheduler marks for its space. Absent, they mark nothing.
   */
  runBeacon?: RunBeacon;

  /**
   * Called with each serving runtime's storage manager before the runtime
   * that uses it is constructed, so a test can replace one of its providers'
   * methods. The returned function, if any, runs once the runtime, and with
   * it the manager, is disposed.
   */
  prepareStorageManager?: (
    manager: LoopbackStorageManager,
    space: MemorySpace,
  ) => (() => void) | void;
};

/**
 * Returns an `ExecutorHost` runtime factory building each serving runtime as
 * described in this module's header. The runtime and its storage manager are
 * disposed together by the dispose function the factory hands back.
 */
export function servingRuntimeFactory(
  options: ServingRuntimeFactoryOptions,
): ExecutorHostOptions["createRuntime"] {
  // A serving runtime yields while it compiles, so the runtimes that share a
  // byte cache take turns, which keeps it compiling a program once.
  const sharedByteCache = options.moduleByteCache === undefined ? {} : {
    moduleByteCache: options.moduleByteCache,
    compileTurns: options.compileClaims ?? new CompileTurns(),
  };
  const seeded = parseSeededSpaceHosts(
    Object.entries(options.spaceHostMap ?? {}).map(([space, host]) =>
      `${space}=${host}`
    ),
  );
  if (seeded !== undefined && "refused" in seeded) {
    throw new Error(
      `the serving runtimes' space hosts are refused: ${seeded.refused}`,
    );
  }
  return (space, context) => {
    const storageManager = LoopbackStorageManager.connect(options.server, {
      as: options.identity,
      clientBuild: options.clientBuild,
      // Naming the home space makes the manager's foreign-space providers
      // gate scoped reads: admitted on the reading actor's own READ grant
      // in the foreign space, which the server's probe resolves, refused
      // otherwise (protocol.md §2's grant-scoped read).
      servingHomeSpace: space,
      ...(context.foreignScopedReadGrant === undefined
        ? {}
        : { foreignScopedReadGrant: context.foreignScopedReadGrant }),
      ...(context.route === undefined ? {} : { route: context.route }),
      ...(seeded === undefined ? {} : { spaceHostMap: seeded.hosts }),
    });
    // Installed ahead of the runtime, so no read this factory could ever
    // perform reaches the session.
    if (context.storeReadThrough !== undefined) {
      storageManager.installStoreReadThrough(space, context.storeReadThrough);
    }
    const release = options.prepareStorageManager?.(storageManager, space);
    const runtime = new Runtime({
      apiUrl: options.apiUrl,
      ...(options.fetch !== undefined ? { fetch: options.fetch } : {}),
      storageManager,
      // The SpaceServer's own runtime (serving-loop.md §3): never the
      // speculation-overlay default. Its factory-time loads commit through
      // the loopback plane, and the wave destination takes over at
      // activation.
      servingPosture: true,
      experimental: {
        ...options.experimental,
        ...SERVING_RUNTIME_EXPERIMENTAL,
      },
      ...sharedByteCache,
      ...(options.moduleCompiler === undefined
        ? {}
        : { moduleCompiler: options.moduleCompiler }),
      ...(options.runBeacon === undefined
        ? {}
        : { runBeacon: options.runBeacon.forSpace(space) }),
    });
    return Promise.resolve({
      runtime,
      // The runtime's dispose closes the storage manager it was given.
      dispose: async () => {
        try {
          await runtime.dispose();
        } finally {
          release?.();
        }
      },
    });
  };
}
