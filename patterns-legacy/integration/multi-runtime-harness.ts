/**
 * Multi-runtime pattern test harness.
 *
 * Runs the same piece in SEVERAL runtimes — one per (identity, session) pair,
 * each in its own Deno Worker realm — all backed by one shared storage
 * server. This is the headless equivalent of multiple users (or multiple
 * tabs of one user) having the same piece open simultaneously, and is the
 * only way to meaningfully exercise `PerUser` / `PerSession` scoped state
 * and cross-client reactivity in a pattern test:
 *
 * - distinct identities → distinct `user:<did>` storage partitions
 * - distinct harness sessions → distinct `session:<did>:<id>` partitions
 * - `PerSpace` state is shared and propagates via subscription push
 *
 * Workers are essential, not an optimization: one JS realm cannot host two
 * runtimes (verified-load registries, frame stacks and similar module-level
 * state cross-talk), and production never does — every browser tab or CLI
 * process is its own realm. The harness hosts a storage server and the
 * authored patterns tree. It runs in-process by default and can restart a
 * parked standalone server in a child process. Pass `apiUrl` to target a
 * running toolshed. Serving that tree is what lets a session resolve a
 * `system:` origin, and so what lets a `#profile` wish open its real create
 * surface rather than an account of why it could not.
 *
 * POSTURE (server-execution v2): the posture resolves the way a deployed
 * entry point resolves it — the first session's explicit override, then the
 * canonical env mapping, then the first-party default — and the self-hosted
 * server matches it. OFF, it is a plain standalone storage server. ON, it is
 * a serving one (`listenServingMemoryServer()`), with an `ExecutorHost`
 * serving loop over it as a serving toolshed has, so the events the worker
 * clients append are delivered. A storage server without that loop under ON
 * clients is a topology no deployment produces, in which every cross-session
 * consequence silently never happens.
 */

import { fromFileUrl } from "@std/path/from-file-url";
import { join } from "@std/path/join";

import type { JSONSchema } from "@commonfabric/api";
import type { FabricValue } from "@commonfabric/data-model";
import {
  fabricFromRealmValue,
  realmFromFabricValue,
} from "@commonfabric/data-model/codecs";
import { type DID, Identity } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import { resolveSpaceStoreUrl } from "@commonfabric/memory/v2/storage-path";
import type {
  AdmittedCommitNotice,
  MemoryAclMode,
  Server as MemoryServer,
} from "@commonfabric/memory/v2/server";
import { SERVER_EXECUTION_DEFAULT_ENABLED } from "@commonfabric/memory/v2/server-execution-default";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import {
  experimentalOptionsFromEnv,
  getPatternEnvironment,
  PATTERN_COVERAGE_MULTI_RUNTIME_TEST_NAME,
  type PatternCoverageData,
  type PatternEnvironment,
  setPatternEnvironment,
  writePatternCoverageLcov,
} from "@commonfabric/runner";
import {
  CHECKOUT_ROOT,
  patternCoverageCollector,
  patternCoverageDir,
  PATTERNS_ROOT,
} from "@commonfabric/integration/pattern-coverage";
import { createTestSpace } from "@commonfabric/integration/test-space";
import type {
  CfcConfClause,
  CfcWriteFloorMode,
} from "@commonfabric/runner/cfc";
import { ExecutorHost } from "@commonfabric/runner/executor/host";
import { servingLoopDiagnostics } from "@commonfabric/runner/executor/serving-loop-diagnostics";
import {
  listenServingMemoryServer,
  policyFromEnvironment,
  runsInWorker,
} from "@commonfabric/runner/executor/serving-memory-server.deno";
import { servingRuntimeFactory } from "@commonfabric/runner/executor/serving-runtime";
import type {
  ServingLoopDiagnostics,
  ServingLoopHandle,
} from "@commonfabric/runner/executor/serving-worker-host";
import type { ServingLoopStats } from "@commonfabric/runner/executor/stats";
import { PatternsRoute } from "@commonfabric/runner/patterns-route.deno";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import {
  getLoggerCountsBreakdown,
  getTimingStatsBreakdown,
} from "@commonfabric/logger";
import { terminateWorker } from "@commonfabric/platform/worker-lifetime";
import {
  type CommitRejection,
  type PieceAddress,
  type RuntimeDiagnosticsSnapshot,
  type TrustedUiDescriptor,
  type WorkerRequest,
  type WorkerResponse,
} from "./multi-runtime-ipc.ts";
import { awaitAdmitted } from "../../runtime/runner/test/support/serving-waits.ts";

import {
  type initializePiecesController,
  moduleByteCache,
} from "./pieces-controller.ts";
import { namesInstancesByDefault } from "@commonfabric/runner/storage/cache.deno";
import { DelayProxy, type TransportChunk } from "./delay-proxy.ts";
import { startParkedMemoryProcess } from "./parked-memory-process.ts";

/** Host CFC settings carried into each independent test runtime. */
export type MultiRuntimeCfcOptions = Pick<
  Parameters<typeof initializePiecesController>[0],
  | "cfcEnforcementMode"
  | "cfcFlowLabels"
  | "cfcReadMaxConfidentiality"
  | "experimental"
>;

export type { PieceAddress, TrustedUiDescriptor };
export type { CommitRejection, RuntimeDiagnosticsSnapshot };

/**
 * One entry of a stored label map, its label resolved. The clauses and atoms
 * are left unchecked, for a test to narrow to the atoms it asserts on.
 */
export interface StoredLabelEntry {
  /** The path the label applies at. */
  path: string[];

  /** What produced the entry, such as `declared` or `link`. */
  origin?: string;

  /** The observation class the entry records. */
  observes?: string;

  /** The label, read out of its label document when stored by reference. */
  label: { confidentiality?: unknown[]; integrity?: unknown[] };
}

export interface MultiRuntimeSessionSpec {
  /** Explicit host policy for this session and, for the first session, creation. */
  cfc?: Omit<MultiRuntimeCfcOptions, "cfcReadMaxConfidentiality">;

  /**
   * The read ceiling (`cfcReadMaxConfidentiality`) of this session's runtime,
   * given the DID of the harness's space. It is a function because the harness
   * may create that space, whose DID a caller then cannot know in advance.
   */
  readCeiling?: (spaceDid: DID) => readonly CfcConfClause[];
  /** Label used in error messages and as the identity passphrase seed. */
  label: string;

  /**
   * Identity for this session. Pass the same Identity in two specs to model
   * one user with two concurrent sessions (e.g. two browser tabs).
   */
  identity?: Identity;

  /**
   * Test-only network shaping: delay every storage WebSocket frame (both
   * directions) in this session's realm by this many milliseconds. Reproduces
   * multiplayer contention (optimistic pipelining, conflict storms) that
   * near-zero in-process latency hides.
   */
  wsDelayMs?: number;

  /**
   * Test-only network shaping: make this session's inbound storage frames
   * holdable, with `send()`'s `thenHoldInbound` and `releaseInbound()`.
   */
  inboundHold?: boolean;

  /** Routes this session through a test relay backed by the same storage server. */
  apiUrl?: URL;

  /**
   * Hold a rendered view of the piece for the session's life, as a mounted
   * browser does: the worker reconciler's recursive demand over `$UI`, its
   * operations discarded. Without it a session derives only what its watched
   * paths read, so the view's own derivations never run on the client and a
   * measurement of "the view is current" measures the data alone.
   */
  renderView?: boolean;

  /**
   * Declare this session's runtime a web client, as a browser tab's worker
   * is. The runtime then follows the web client's flags: under
   * `EXPERIMENTAL_WEB_VIEW_SCOPED_REPLICATION` it opens the piece by its
   * name and UI tip alone, registers its rendered view (`renderView`) as a
   * view interest the server selects documents for, and runs locally only
   * the actions that selection admits. Unset, the session is an unclassed
   * remote client, which replicates what it watches.
   */
  clientClass?: "web";

  /**
   * Write-side `requiredIntegrity` floor for this session's runtime,
   * overriding the harness-wide setting. Set it per session to model a fleet
   * partway through the staged rollout, where one client already enforces the
   * floor and another does not.
   */
  cfcWriteFloor?: CfcWriteFloorMode;

  /**
   * The profile space this session's runtime answers `#profile` with
   * (`RuntimeOptions.preferredProfileSpace`), as a client acting as one of
   * the user's profiles does. A space the user's home does not list makes
   * the session's `#profile` wish fail rather than answer as another profile.
   */
  preferredProfileSpace?: DID;

  /**
   * A profile this session's runtime suggests for its user's first profile,
   * stored once the runtime starts (`offerProfileSuggestion`), as a host does
   * with the profile an invitation suggests. `picture` is the picture's bytes.
   */
  profileSuggestion?: { name: string; picture?: number[] };
}

export interface MultiRuntimeHarnessOptions {
  /** Result paths to keep active, instead of eagerly observing private siblings. */
  watchPaths?: readonly (readonly (string | number)[])[];
  /** Path to the pattern entry file (e.g. `<dir>/main.tsx`). */
  programPath: string;

  /** Module-resolution root, usually the `patterns` directory. */
  rootPath: string;

  /**
   * Data files to store with the pattern, as paths on disk. A file the pattern
   * reads with `dataFile()` is attached from that call alone and needs no
   * entry here; this is for a file the source cannot name. The bootstrap
   * worker compiles the pattern in its own process, so these travel with the
   * request rather than being attached here.
   */
  dataFilePaths?: readonly string[];

  /** Optional initial pattern input for the bootstrap-created piece. */
  input?: Record<string, FabricValue>;

  /** Enable scheduler graph/stats/action diagnostics for this harness run. */
  diagnostics?: boolean;

  /**
   * Record every commit the sessions have refused, for
   * {@link MultiRuntimeSession.rejections}. Separate from `diagnostics`
   * because it costs a listener and an array, while that costs the
   * scheduler's per-action tracing; a test measuring contention wants the
   * first and not the second.
   */
  recordRejections?: boolean;
  sessions: (string | MultiRuntimeSessionSpec)[];

  /**
   * The space every session opens the piece in. Opening a space never creates
   * it, so one passed here must already exist on the server and grant every
   * session's identity what that session needs; this is for a space made on the
   * toolshed `apiUrl` names. When absent, the harness creates a space owned by
   * the first session's identity, which authors the piece, and writable by
   * every other session's.
   */
  spaceDid?: DID;

  /**
   * When set, sessions talk to a running toolshed at this URL instead of the
   * self-hosted in-process storage server.
   */
  apiUrl?: URL;

  /**
   * The access-list mode of the self-hosted storage server. Under server
   * execution its serving loop's identity is the server's delegating
   * principal, as a toolshed running server execution lists its own. Absent,
   * the server has no access-list configuration, which is `off`: no access
   * check refuses anything, so a session reads a space it was never granted.
   * A deployed toolshed runs `enforce`. Not accepted with `apiUrl`, whose
   * toolshed has a mode of its own.
   */
  aclMode?: MemoryAclMode;

  /**
   * Routes harness clients through a socket proxy. The default RTT is 50 ms.
   * A session cannot also override the harness address.
   */
  socketDelay?: { rttMs?: number; observe?: (chunk: TransportChunk) => void };

  /**
   * Caller-owned directory URL for a file-backed standalone server. When
   * server execution is on, its serving loop runs on the harness thread.
   */
  fileStore?: URL;

  /**
   * Seeds the piece, closes the standalone server, then checks its SQLite
   * files before any request to the restarted server. Requires `fileStore`.
   */
  parkedStart?: {
    /** Restarts the standalone server in a child process with server execution off. */
    separateProcess?: boolean;

    /** Observes the unopened database path and the restarted server's PID. */
    verified?: (path: string, serverPid: number) => void | Promise<void>;
  };

  /**
   * Write-side `requiredIntegrity` floor for every runtime this harness
   * creates, the bootstrap worker that authors the piece included. Defaults to
   * the runtime's own default, which is `off`.
   */
  cfcWriteFloor?: CfcWriteFloorMode;
}

const DEFAULT_TIMEOUT_MS = 30_000;

/**
 * The claims harnesses in this process hold on its pattern environment,
 * oldest first, each with the environment that was in force when it was
 * made. The environment is the newest claim's; releasing a claim hands what it
 * found to the claim made after it, or puts it back when there is none.
 */
const patternEnvironmentClaims: {
  claim: symbol;
  previous: PatternEnvironment;
}[] = [];

/**
 * Sets this process's pattern environment to `apiUrl`, and returns what
 * releases that claim, once however many times it is called. A harness
 * released while one made after it still holds a claim leaves that one's
 * environment in force.
 */
export function claimPatternEnvironment(apiUrl: URL): () => void {
  const claim = Symbol("pattern environment claim");
  patternEnvironmentClaims.push({ claim, previous: getPatternEnvironment() });
  setPatternEnvironment({ apiUrl });
  return () => {
    const index = patternEnvironmentClaims.findIndex((each) =>
      each.claim === claim
    );
    if (index === -1) return;
    const [released] = patternEnvironmentClaims.splice(index, 1);
    const next = patternEnvironmentClaims[index];
    if (next === undefined) setPatternEnvironment(released.previous);
    else next.previous = released.previous;
  };
}

/**
 * The authored patterns tree this repository deploys, served at the same
 * address as the in-process storage server.
 *
 * A runtime resolves a `system:` provenance ref — the origin the wish
 * builtin's sidecar surfaces record, and the one a space root carries —
 * against the host serving its space. Self-hosting storage and leaving that
 * route unanswered is a topology no deployment has, and under it a piece
 * whose identity is a profile cell never gets its create surface. Answering it
 * here is what lets a headless multi-runtime test drive the real resolution.
 *
 * One route for the process: it computes each pattern's closure identity once
 * and holds it, and every harness in a run wants the same answers.
 */
let patternsRoute: PatternsRoute | undefined;
export function systemPatternsRoute(): PatternsRoute {
  return patternsRoute ??= new PatternsRoute(
    fromFileUrl(new URL("..", import.meta.url)),
  );
}

/**
 * A function that runs `build` on its first call and returns the promise that
 * call made, on that call and every later one.
 *
 * A test file whose tests share a scenario's setup makes the setup one of
 * these, called by the tests that read it. A lane that runs one test of a file
 * registers the others as ignored, and runs every `beforeAll` in the file
 * whatever it chose, so a scenario set up in a `beforeAll` costs every such
 * lane the whole file's setup.
 */
export function once<T>(build: () => Promise<T>): () => Promise<T> {
  let built: Promise<T> | undefined;
  return () => built ??= build();
}

/**
 * Whether a harness runs the server-execution ON posture, given what its first
 * session's `cfc.experimental.serverExecution` asks for: that, else the
 * canonical environment mapping, else the first-party default, as the
 * header's POSTURE block describes. A test whose expectations differ by
 * posture resolves it here, with the same `explicit` its harness is given.
 */
export function resolveServerExecution(explicit?: boolean): boolean {
  return explicit ??
    experimentalOptionsFromEnv(Deno.env.get).serverExecution ??
    SERVER_EXECUTION_DEFAULT_ENABLED;
}

const coverageFile =
  `multi-runtime-${Deno.pid}-${crypto.randomUUID()}.pattern-coverage.lcov`;

class WorkerClient {
  #worker: Worker;
  #ready = false;
  #terminated = false;
  #failure?: string;
  #lifetimeLock?: string;
  #nextId = 1;
  #pending = new Map<
    number,
    {
      request: WorkerRequest;
      resolve: (value: FabricValue) => void;
      reject: (error: Error) => void;
    }
  >();
  readonly label: string;

  constructor(label: string) {
    this.label = label;
    this.#worker = new Worker(
      new URL("./multi-runtime-worker.ts", import.meta.url),
      { type: "module", name: `multi-runtime:${label}` },
    );
    this.#worker.onmessage = (event: MessageEvent<WorkerResponse>) => {
      if ("ready" in event.data) {
        this.#ready = true;
        this.#lifetimeLock = event.data.lifetimeLock;
        if (this.#lifetimeLock !== undefined) {
          // The worker holds this lock until its runtime has been torn down,
          // so being granted it means the worker will reply to nothing more.
          void navigator.locks.request(
            this.#lifetimeLock,
            () => this.#fail("worker exited"),
          );
        }
        for (const pending of this.#pending.values()) {
          this.#worker.postMessage(pending.request);
        }
        return;
      }
      const pending = this.#pending.get(event.data.id);
      if (!pending) return;
      this.#pending.delete(event.data.id);
      if ("error" in event.data) {
        pending.reject(
          new Error(`[${this.label}] ${event.data.error}`),
        );
      } else {
        try {
          pending.resolve(fabricFromRealmValue(event.data.ok));
        } catch (error) {
          pending.reject(
            new Error(`[${this.label}] undecodable answer`, { cause: error }),
          );
        }
      }
    };
    this.#worker.onerror = (event) => {
      this.#fail(`worker error: ${event.message}`);
    };
  }

  /**
   * Calls `cmd` in the worker realm, answering with what it returns.
   *
   * `args` and the answer each cross as one `codec-realm` encoding, so both
   * carry the whole `FabricValue` domain.
   *
   * The call waits for the worker's reply however long it takes. It is
   * rejected, with an error naming it, once the worker errors, exits, or is
   * terminated, and a call made after any of those is rejected at once.
   */
  call(
    cmd: string,
    args: Record<string, FabricValue> = {},
  ): Promise<FabricValue> {
    if (this.#failure !== undefined) {
      return Promise.reject(this.#failureError(cmd));
    }
    const id = this.#nextId++;
    const request: WorkerRequest = {
      id,
      cmd,
      args: realmFromFabricValue(args),
    };
    return new Promise<FabricValue>((resolve, reject) => {
      this.#pending.set(id, { request, resolve, reject });
      if (this.#ready) this.#worker.postMessage(request);
    });
  }

  /**
   * Collects this realm before releasing its runtime and instrumented graph.
   * A terminated realm has neither to give, so disposing one does nothing.
   */
  async dispose(): Promise<void> {
    if (this.#terminated) return;
    const collector = patternCoverageCollector();
    const directory = patternCoverageDir();
    if (collector && directory) {
      const data = await this.call("patternCoverage");
      if (data) collector.ingest(data as unknown as PatternCoverageData);
      await writePatternCoverageLcov(collector, join(directory, coverageFile), {
        root: PATTERNS_ROOT,
        checkoutRoot: CHECKOUT_ROOT,
        testName: PATTERN_COVERAGE_MULTI_RUNTIME_TEST_NAME,
      });
    }
    await this.call("dispose");
  }

  /**
   * Rejects every call in flight, and terminates the worker, settling once it
   * has been torn down. A call made after this is refused at once.
   */
  async terminate(): Promise<void> {
    this.#terminated = true;
    this.#fail("worker terminated");
    await terminateWorker(this.#worker, this.#lifetimeLock);
  }

  /**
   * Rejects every call in flight, and every later one, for `reason`. The
   * first reason given is the one every rejection carries.
   */
  #fail(reason: string): void {
    this.#failure ??= reason;
    for (const pending of this.#pending.values()) {
      pending.reject(this.#failureError(pending.request.cmd));
    }
    this.#pending.clear();
  }

  /** The error that rejects a call of `cmd` once this worker has failed. */
  #failureError(cmd: string): Error {
    return new Error(`[${this.label}] ${cmd}: ${this.#failure}`);
  }
}

export class MultiRuntimeSession {
  readonly label: string;
  readonly identity: Identity;
  #client: WorkerClient;

  constructor(label: string, identity: Identity, client: WorkerClient) {
    this.label = label;
    this.identity = identity;
    this.#client = client;
  }

  /**
   * Send an event to a handler stream exposed on the piece result. Pass
   * `trustedUi` to emulate a genuine user interaction on a trusted CFC
   * surface (required for trusted-action handlers). Pass `piece` to send to a
   * stream on another piece's result instead, as for {@link read}.
   *
   * Pass `thenHoldInbound` to hold every storage frame this session receives
   * from the moment the event has run here until `releaseInbound()`, on a
   * session created with `inboundHold: true`. Its replica then stays as it
   * is, whatever other sessions commit, and nothing the server sends back
   * reaches it: no commit confirmation, and no consequence of an event it
   * fired, so the speculative writes of the event's run here stand. What it
   * sends goes out as usual.
   */
  async send(
    handler: string,
    event: FabricValue = {},
    trustedUi?: TrustedUiDescriptor,
    opts: {
      idle?: boolean;
      thenHoldInbound?: boolean;
      piece?: PieceAddress;
    } = {},
  ): Promise<void> {
    await this.#client.call("send", {
      handler,
      event,
      trustedUi,
      idle: opts.idle,
      thenHoldInbound: opts.thenHoldInbound,
      piece: opts.piece,
    });
  }

  /**
   * Set a cell reached from the piece result by `path` with one attempt of the
   * blind write a UI `$value` binding makes: one fresh edit tx and a single
   * commit, without the retry `Runtime.commitUiCellWrite()` gives the UI's
   * write. Returns the commit outcome so tests can observe conflicts. Pass
   * `idle: false` to leave this runtime un-settled (preserves a stale local
   * replica for own-write-race / no-op repros). Pass `piece` to reach the cell
   * from another piece's result instead, as for {@link read}.
   */
  async set(
    path: (string | number)[],
    value: FabricValue,
    opts: { idle?: boolean; piece?: PieceAddress } = {},
  ): Promise<{ ok: boolean; error?: { name?: string; message?: string } }> {
    return await this.#client.call("set", {
      path,
      value,
      idle: opts.idle,
      piece: opts.piece,
    }) as { ok: boolean; error?: { name?: string; message?: string } };
  }

  /**
   * Append `value` to the array cell reached by `path` as a read-modify-write
   * that keeps its read as a compare-and-set precondition, so a concurrent
   * push conflicts rather than being clobbered — unlike the blind `set` above.
   * A UI's `CellHandle.push()` does not take this path: the runtime appends
   * through `Cell.push()`'s mergeable operation instead. Pass `piece` to reach
   * the cell from another piece's result, as for {@link read}.
   */
  async push(
    path: (string | number)[],
    value: FabricValue,
    opts: { idle?: boolean; piece?: PieceAddress } = {},
  ): Promise<{ ok: boolean; error?: { name?: string; message?: string } }> {
    return await this.#client.call("push", {
      path,
      value,
      idle: opts.idle,
      piece: opts.piece,
    }) as { ok: boolean; error?: { name?: string; message?: string } };
  }

  /**
   * Read a value from the piece result, pulling fresh state first. Where the
   * result schema says `asCell` — over a pattern's `[UI]` tree, among other
   * places — the value carries the link that reaches the cell rather than the
   * cell, which belongs to the runtime's own realm. Read a path below such a
   * cell, or use `readRaw`, to reach its contents.
   *
   * Pass `piece` to read from another piece's result instead: one living in a
   * space of its own, say, which the harness's piece holds a link to. Its
   * address is what {@link link} returns for that link. The first command in
   * this session to address a piece starts it here and syncs it. Each one
   * throws the server's refusal once this session's identity may not read the
   * space the piece lives in, whether it never could or has been revoked.
   */
  async read(
    path: (string | number)[] = [],
    opts: { piece?: PieceAddress } = {},
  ): Promise<FabricValue> {
    return await this.#client.call("read", { path, piece: opts.piece });
  }

  /**
   * Read a value from the piece result through `schema`, a reader's own
   * schema, rather than through the result schema: as a client that demands
   * the fields it draws reads them. The walk starts from the result's raw
   * link, and the result above `path` is not pulled first, so the value is
   * the one `schema` alone shapes. Links and `piece` are as for {@link read}.
   */
  async readAs(
    path: (string | number)[],
    schema: JSONSchema,
    opts: { piece?: PieceAddress } = {},
  ): Promise<FabricValue> {
    return await this.#client.call("readAs", {
      path,
      schema,
      piece: opts.piece,
    });
  }

  /**
   * Read the RAW stored value at `path` (links resolved to the target cell,
   * no result-schema shaping) — for state the declared schema does not
   * carry, e.g. a query result's `requestHash`. Pass `piece` to read from
   * another piece's result, as for {@link read}.
   */
  async readRaw(
    path: (string | number)[] = [],
    opts: { piece?: PieceAddress } = {},
  ): Promise<FabricValue> {
    return await this.#client.call("readRaw", { path, piece: opts.piece });
  }

  /**
   * Mint a cell in this runtime's space holding `value`, and answer with the
   * link that reaches it. `cause` names the cell: the same cause is the same
   * cell, a different cause a different one.
   *
   * The link is ordinary data, so it can be passed straight back in a `send`
   * event to reach a handler input declared `asCell`. That is how a headless
   * caller hands a pattern a cell it did not create — a viewer identity, say,
   * where a browser would supply a resolved `#profile`.
   */
  async createCell(
    cause: FabricValue,
    value: FabricValue,
  ): Promise<FabricValue> {
    return await this.#client.call("createCell", { cause, value });
  }

  /**
   * Mint a profile of this session's own, holding `name`, in a space created
   * for it that admits this session's identity, and whoever `grants` names,
   * and answer with the link that reaches it. Its label attests this session's
   * identity with `represents-principal`, as a Fabric profile's does, so a
   * session the space refuses can't read whom it attests. The link can be
   * passed back in a `send` event, as {@link createCell}'s can.
   */
  async createOwnProfile(
    name: string,
    grants: ACL = {},
  ): Promise<FabricValue> {
    return await this.#client.call("createOwnProfile", {
      name,
      grants: grants as FabricValue,
    });
  }

  /**
   * The profile stored as suggested for this session's user, with its
   * picture's bytes as numbers, or `undefined` when none is stored.
   */
  async profileSuggestion(): Promise<
    { name?: string; picture?: number[] } | undefined
  > {
    return await this.#client.call("profileSuggestion", {}) as
      | { name?: string; picture?: number[] }
      | undefined;
  }

  /**
   * Have this session's runtime reconsider `space` after it was refused, as
   * the shell's Retry does. A permanent refusal is retained until the
   * runtime hears the verdict may have changed: an ACL notice on a session it
   * holds, the server's `session/admissible` hint on the connection the
   * refusal came on (which the storage manager answers with a retry of its
   * own), or an explicit retry such as the shell's Retry or this. With one
   * connection per space, the default and what these sessions use, a refused
   * open closes its connection, and the server sends the hint on the
   * connections the runtime's other spaces hold; a runtime holding none
   * keeps the refusal until a retry.
   */
  async retrySpaceAccess(space: string): Promise<void> {
    await this.#client.call("retrySpaceAccess", { space });
  }

  /**
   * Offers `space` to `principal` through the profile at `profile`, as an
   * OWNER of `space`, by this session's identity, by the space-level offer
   * the shell's people panel and a service's share verbs make
   * (`offerSocialSpace()`), as an offer to the person under the key `id` and
   * `title`, and returns the outcome, without the inbox it names.
   */
  async offerSpace(
    space: string,
    principal: string,
    profile: { id: string; space: string; path: readonly string[] },
    id: string,
    title: string,
  ): Promise<Record<string, unknown>> {
    return await this.#client.call("offerSpace", {
      space,
      principal,
      profile: {
        id: profile.id,
        space: profile.space,
        path: [...profile.path],
      },
      id,
      title,
    }) as Record<string, unknown>;
  }

  /**
   * Grants `user`, a principal's DID, OWNER of `space`, as an OWNER of it, by
   * this session's identity, as offering someone the space does.
   */
  async grantOwner(space: string, user: string): Promise<void> {
    await this.#client.call("grantOwner", { space, user });
  }

  /**
   * Removes `user`, a principal's DID or `*`, from the access list of `space`,
   * as an OWNER of it, by this session's identity.
   */
  async removeFromAccessList(space: string, user: string): Promise<void> {
    await this.#client.call("removeFromAccessList", { space, user });
  }

  /**
   * Deletes `space`, whose sole member this session's identity is. The memory
   * server refuses the space to everyone from then on.
   */
  async deleteSpace(space: string): Promise<void> {
    await this.#client.call("deleteSpace", { space });
  }

  /**
   * Whether this runtime retains a refusal of `space`, asked without opening
   * the space, so the answer is the runtime's own and no retry of this
   * call's.
   */
  async spaceRefused(space: string): Promise<boolean> {
    return await this.#client.call("spaceRefused", { space }) as boolean;
  }

  /**
   * Inspect the normalized link (id, space, scope) at `path` in the result,
   * or in another piece's result when `piece` is given, as for {@link read}.
   * The link at a path holding a piece is that piece's {@link PieceAddress}.
   */
  async link(
    path: (string | number)[] = [],
    opts: { piece?: PieceAddress } = {},
  ): Promise<{ id: string; space: string; scope: string; path: string[] }> {
    return await this.#client.call("link", { path, piece: opts.piece }) as {
      id: string;
      space: string;
      scope: string;
      path: string[];
    };
  }

  /**
   * Raw replica read at an explicit storage address — bypasses the piece
   * result / schema / link resolution. Distinguishes "replica lacks the doc"
   * from "schema-aware read fails to resolve it".
   */
  async rawRead(
    address: {
      id: string;
      space: string;
      path?: (string | number)[];
      scope?: FabricValue;
    },
  ): Promise<{ ok: boolean; value?: FabricValue; error?: string }> {
    return await this.#client.call("rawRead", address) as {
      ok: boolean;
      value?: FabricValue;
      error?: string;
    };
  }

  /**
   * The label-map entries stored for the document at an explicit storage
   * address, each label resolved, so a label the envelope holds by reference
   * to its `cid:` label document reads the same as one held inline. Empty
   * when the document stores no envelope.
   */
  async storedLabelEntries(
    address: { id: string; space: string; scope?: FabricValue },
  ): Promise<StoredLabelEntry[]> {
    return await this.#client.call(
      "storedLabelEntries",
      address,
    ) as unknown as StoredLabelEntry[];
  }

  /**
   * Raw write of a whole document at an explicit storage address, in a commit
   * nothing prepares, for a test to store what no pattern here writes.
   */
  async rawWrite(
    address: { id: string; space: string; scope?: FabricValue },
    value: FabricValue,
  ): Promise<void> {
    await this.#client.call("rawWrite", { ...address, value });
  }

  async idle(): Promise<void> {
    await this.#client.call("idle");
  }

  /**
   * Wait — with no budget — until every event THIS session fired has its
   * terminal consequence (consequenced, errored, dropped, or refused)
   * arrived back here: the overlay's outstanding-intent set is empty
   * (speculation.md §4 step 2). Instant on the OFF arm and when nothing
   * is outstanding. A consequence that never arrives leaves this pending
   * until the run is stopped.
   *
   * This is the gate between two CHAINED events whose second served
   * handler reads state the first one writes (a draft-then-trusted-
   * action pair): events on different streams have no cross-stream
   * serve-order guarantee (events.md §2), so firing the second while
   * the first is in flight can serve it against a pre-first view — a
   * precondition-reading handler then no-ops silently, an interleaving
   * the real UI forbids (the trusted control stays disabled until the
   * served precondition round-trips). Await this before the second
   * fire; once the first consequence has arrived back, its commit is
   * in the space's history and every later-fired event is served
   * against a view that includes it.
   */
  async awaitEventConsequences(): Promise<void> {
    await this.#client.call("awaitEventConsequences");
  }

  /**
   * Resolve once this replica's list at `path`, read as a map from each
   * element's values at the `keys` paths to its value at the `valueKey` path,
   * equals `expected`: the same keys and no others, each at its expected
   * value. A path descends through a cell where an element holds one, so a
   * key may name a field of the row's author; build `expected` with
   * `rowKeyOf` from `@commonfabric/integration/row-key`. Read at this
   * runtime's quiescence and woken by the list's own changes, so it is the
   * moment this session's view of the list is current, on either arm.
   */
  async waitForRows(
    path: (string | number)[],
    keys: (string | number)[][],
    valueKey: (string | number)[],
    expected: Record<string, string>,
    opts: { piece?: PieceAddress } = {},
  ): Promise<void> {
    await this.#client.call("waitForRows", {
      path,
      keys,
      valueKey,
      expected,
      piece: opts.piece,
    });
  }

  /**
   * How many events this session fired whose consequence has yet to arrive
   * back here, or `null` on the OFF arm, which does not track them.
   */
  async outstandingEventCount(): Promise<number | null> {
    return await this.#client.call("outstandingEventCount") as number | null;
  }

  /**
   * Deliver the frames held since a `send()` with `thenHoldInbound`, in the
   * order they arrived, and settle this runtime's reactivity.
   */
  async releaseInbound(): Promise<void> {
    await this.#client.call("releaseInbound");
  }

  /**
   * Force an ordered-after round trip on this runtime's open space connections,
   * so any subscription fan-out the server has already sent has landed here.
   * See `MultiRuntimeHarness.settle`.
   */
  async barrier(): Promise<void> {
    await this.#client.call("barrier");
  }

  /**
   * The rendered view's reconciliation errors since the last call, as
   * messages; empty when the view, if the session holds one, mounted and
   * reconciled cleanly. A test that measures a rendered view reads this
   * outside its measured interval and fails on anything here, since a view
   * that failed to mount derives nothing and would pass as a fast one.
   */
  async renderErrors(): Promise<string[]> {
    return await this.#client.call("renderErrors") as string[];
  }

  /**
   * The timing measures this session's loggers emitted since the last call,
   * in the shape the perf-investigation scripts read; empty unless the worker
   * runs with `CF_TIMING_MEASURES=1` in its environment. Drained on each call.
   */
  async timingMeasures(): Promise<
    { name: string; startTime: number; duration: number }[]
  > {
    return await this.#client.call("timingMeasures") as {
      name: string;
      startTime: number;
      duration: number;
    }[];
  }

  /** Capture scheduler graph, settle stats history, and action run trace. */
  async diagnostics(): Promise<RuntimeDiagnosticsSnapshot> {
    return await this.#client.call("diagnostics") as RuntimeDiagnosticsSnapshot;
  }

  /**
   * Every commit this session had refused since {@link clearRejections},
   * oldest first, each carrying the rejection's text and the addresses the
   * commit read and wrote. Throws unless the harness was created with
   * `recordRejections`, so a test that forgets it fails rather than reading
   * an empty list as an absence of refusals.
   *
   * These say what each refusal was over, which separates a document two
   * sessions contend for from a commit dropped behind one that was. The
   * `commit-revert` count in `loggerCounts` covers much the same population
   * but is not the same measure: a revert is logged only for a commit with
   * semantic operations and a subscriber to notify.
   */
  async rejections(): Promise<CommitRejection[]> {
    const { rejections } = await this.#client.call("rejections") as {
      rejections: CommitRejection[];
    };
    return rejections;
  }

  /** Drop what {@link rejections} has recorded, opening a fresh window. */
  async clearRejections(): Promise<void> {
    await this.#client.call("clearRejections");
  }

  /** Per-logger message counts (logger name -> key -> {total,...}). */
  async loggerCounts(): Promise<
    Record<string, Record<string, { total: number }>> & { total: number }
  > {
    return await this.#client.call("loggerCounts") as
      & Record<
        string,
        Record<string, { total: number }>
      >
      & { total: number };
  }

  async disposeSession(): Promise<void> {
    try {
      await this.#client.dispose();
    } finally {
      await this.#client.terminate();
    }
  }

  /** @internal */
  client(): WorkerClient {
    return this.#client;
  }
}

/**
 * `spec` as a full session spec, with the identity it names or else one derived
 * from its label.
 */
async function withIdentity(
  spec: string | MultiRuntimeSessionSpec,
): Promise<MultiRuntimeSessionSpec & { identity: Identity }> {
  const normalized: MultiRuntimeSessionSpec = typeof spec === "string"
    ? { label: spec }
    : spec;
  const identity = normalized.identity ??
    await Identity.fromPassphrase(
      `multi-runtime-harness ${normalized.label}`,
      { implementation: "noble" },
    );
  return { ...normalized, identity };
}

/**
 * Finds open descriptors for the database and its SQLite sidecars. The caller
 * supplies the absolute database path and the process hosting it.
 */
export async function openSpaceFiles(
  path: string,
  pid: number,
): Promise<string[]> {
  const matches = (name: string) =>
    name === path || ["-wal", "-shm", "-journal"].some((suffix) =>
      name === path + suffix || name === path + suffix + " (deleted)"
    ) || name === path + " (deleted)";
  if (Deno.build.os === "linux") {
    const directory = `/proc/${pid}/fd`;
    const paths: string[] = [];
    for await (const entry of Deno.readDir(directory)) {
      try {
        paths.push(await Deno.readLink(join(directory, entry.name)));
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      }
    }
    return paths.filter(matches);
  }
  const { code, stdout, stderr } = await new Deno.Command("lsof", {
    args: ["-nP", "-a", "-p", String(pid), "-Fn"],
    stdout: "piped",
    stderr: "piped",
  }).output();
  if (code !== 0) {
    throw new Error(
      `lsof could not inspect process ${pid}: ${
        new TextDecoder().decode(stderr)
      }`,
    );
  }
  return new TextDecoder().decode(stdout).split("\n")
    .filter((line) => line.startsWith("n"))
    .map((line) => line.slice(1)).filter(matches);
}

/** Attaches the ordinary serving host to a caller-owned standalone store. */
async function startFileServingServer(
  store: URL,
  aclMode: MemoryAclMode | undefined,
  serve: (request: Request) => Promise<Response | undefined>,
): Promise<HostedServer & { url: URL }> {
  const identity = await Identity.generate();
  const memory = StandaloneMemoryServer.start({
    store,
    acl: { mode: aclMode ?? "off", delegatingDids: [identity.did()] },
    serve,
    namesInstances: () => namesInstancesByDefault(),
  });
  try {
    const host = new ExecutorHost({
      server: memory.server,
      serviceIdentity: identity.did(),
      createRuntime: servingRuntimeFactory({
        server: memory.server,
        identity,
        apiUrl: memory.url,
        moduleByteCache,
      }),
      policy: policyFromEnvironment(undefined),
    });
    return {
      url: memory.url,
      server: memory.server,
      host: {
        diagnostics: () => Promise.resolve(servingLoopDiagnostics()),
        stats: () => host.stats(),
      },
      idle: () => memory.idle(),
      close: async () => {
        try {
          await host.close();
        } finally {
          await memory.close();
        }
      },
    };
  } catch (error) {
    await memory.close();
    throw error;
  }
}

/** A server the harness owns. */
type HostedServer = {
  /** The memory server's commit observer, available for in-process servers. */
  readonly server?: Pick<MemoryServer, "watchAdmittedCommits">;

  /** The child process's PID when the server runs outside the harness. */
  readonly pid?: number;

  /** The serving loop, when the server has one. */
  readonly host?: Pick<ServingLoopHandle, "diagnostics" | "stats">;

  /** The server's `idle()`, which covers storage and not a serving loop. */
  idle(): Promise<void>;

  /** Closes the server, and its serving loop first when it has one. */
  close(): Promise<void>;
};

export class MultiRuntimeHarness {
  readonly sessions: MultiRuntimeSession[];
  readonly spaceDid: DID;
  readonly pieceId: string;
  #server?: HostedServer;
  #awaitsServedConsequences: boolean;
  #releasePatternEnvironment: () => void;
  #proxy?: DelayProxy;
  #startSession: (
    spec: string | MultiRuntimeSessionSpec,
  ) => Promise<MultiRuntimeSession>;
  /** The labels of the sessions `addSession()` is still starting. */
  readonly #startingLabels = new Set<string>();

  private constructor(
    sessions: MultiRuntimeSession[],
    spaceDid: DID,
    pieceId: string,
    server: HostedServer | undefined,
    awaitsServedConsequences: boolean,
    releasePatternEnvironment: () => void,
    startSession: (
      spec: string | MultiRuntimeSessionSpec,
    ) => Promise<MultiRuntimeSession>,
    proxy?: DelayProxy,
  ) {
    this.sessions = sessions;
    this.spaceDid = spaceDid;
    this.pieceId = pieceId;
    this.#server = server;
    this.#awaitsServedConsequences = awaitsServedConsequences;
    this.#releasePatternEnvironment = releasePatternEnvironment;
    this.#startSession = startSession;
    this.#proxy = proxy;
  }

  static async create(
    options: MultiRuntimeHarnessOptions,
  ): Promise<MultiRuntimeHarness> {
    if (options.sessions.length === 0) {
      throw new Error("MultiRuntimeHarness needs at least one session");
    }
    if (options.aclMode !== undefined && options.apiUrl !== undefined) {
      throw new Error(
        "`aclMode` configures the storage server the harness hosts, and " +
          "this harness targets a running toolshed",
      );
    }
    // Resolve the posture exactly like a deployed entry point (canonical env
    // mapping, else the first-party default), and host a server matching it —
    // see the header's POSTURE block.
    const firstSession = options.sessions[0];
    const explicitServerExecution = typeof firstSession === "string"
      ? undefined
      : firstSession.cfc?.experimental?.serverExecution;
    const serverExecutionOn = resolveServerExecution(explicitServerExecution);
    const serve = (request: Request) => systemPatternsRoute().serve(request);
    const { aclMode } = options;
    if (
      options.fileStore !== undefined &&
      (options.fileStore.protocol !== "file:" ||
        !options.fileStore.pathname.endsWith("/") ||
        options.apiUrl !== undefined)
    ) {
      throw new Error(
        "fileStore needs a directory URL and a harness-hosted server",
      );
    }
    if (options.parkedStart && !options.fileStore) {
      throw new Error("parkedStart needs a fileStore");
    }
    if (options.parkedStart?.separateProcess && serverExecutionOn) {
      throw new Error("A separate parked server needs server execution off");
    }
    const namesInstances = () =>
      namesInstancesByDefault(
        typeof firstSession === "string"
          ? undefined
          : firstSession.cfc?.experimental,
      );
    const startLocal = () => {
      if (serverExecutionOn && options.fileStore) {
        return startFileServingServer(options.fileStore, aclMode, serve);
      }
      return serverExecutionOn
        ? listenServingMemoryServer({
          serve,
          aclMode,
          // The suite's compile byte cache, the one `pieces-controller.ts`
          // holds for this realm, shared by every serving runtime: a space that
          // reactivates, or another space serving the same program, skips the
          // transform-and-emit step on this thread. A loop the environment puts
          // in a worker takes no closure; the worker builds a cache of its own.
          ...(runsInWorker() ? {} : { moduleByteCache }),
        })
        : StandaloneMemoryServer.start({
          // The posture of a toolshed whose runtimes run the first session's
          // flags (INV-16), as the server-execution posture above is read.
          namesInstances,
          serve,
          store: options.fileStore,
          ...(aclMode !== undefined ? { acl: { mode: aclMode } } : {}),
        });
    };
    let server: (HostedServer & { url: URL }) | undefined =
      options.apiUrl === undefined ? await startLocal() : undefined;
    const targetUrl = options.apiUrl ?? server!.url;
    let proxy: DelayProxy | undefined;
    let apiUrl = targetUrl.href;
    // A served handler reads the pattern environment of the realm its
    // serving loop runs in, which a toolshed sets to its own address. The
    // loop hosted here runs in this process, or in a worker that sets its
    // own, so this process's is set to the address the harness hosts, as a
    // handler run by a session's own runtime sees it, until the harness is
    // disposed or terminated.
    let releasePatternEnvironment = serverExecutionOn && server !== undefined
      ? claimPatternEnvironment(targetUrl)
      : () => {};

    const sessions: MultiRuntimeSession[] = [];
    let bootstrap: WorkerClient | undefined;
    try {
      if (options.socketDelay) {
        proxy = DelayProxy.start(targetUrl, options.socketDelay);
        apiUrl = proxy.url.href;
      }
      const specs = await Promise.all(options.sessions.map(withIdentity));
      const owner = specs[0].identity;
      const grants: ACL = {};
      for (const { identity } of specs.slice(1)) {
        if (identity.did() !== owner.did()) grants[identity.did()] = "WRITE";
      }
      const spaceDid = options.spaceDid ??
        await createTestSpace(owner, { apiUrl: new URL(apiUrl), grants });
      const cfcFor = (spec: MultiRuntimeSessionSpec): FabricValue =>
        ({
          ...spec.cfc,
          ...(spec.readCeiling
            ? { cfcReadMaxConfidentiality: spec.readCeiling(spaceDid) }
            : {}),
        }) as FabricValue;

      const startSession = async (
        spec: string | MultiRuntimeSessionSpec,
      ): Promise<MultiRuntimeSession> => {
        const started = await withIdentity(spec);
        if (options.socketDelay && started.apiUrl) {
          throw new Error(
            "A session with socket delay must use the harness address",
          );
        }
        const cfcWriteFloor = started.cfcWriteFloor ?? options.cfcWriteFloor;
        const client = new WorkerClient(started.label);
        // A worker whose runtime cannot start, as one the access list refuses
        // cannot, is stopped here, since no session holds it.
        await client.call("init", {
          identity: started.identity.keyPair,
          spaceDid,
          apiUrl: started.apiUrl?.href ?? apiUrl,
          diagnostics: options.diagnostics === true,
          recordRejections: options.recordRejections === true,
          cfc: cfcFor(started),
          watchPaths: options.watchPaths as FabricValue,
          ...(started.renderView === true ? { renderView: true } : {}),
          ...(started.clientClass !== undefined
            ? { clientClass: started.clientClass }
            : {}),
          ...(started.wsDelayMs !== undefined
            ? { wsDelayMs: started.wsDelayMs }
            : {}),
          ...(started.inboundHold === true ? { inboundHold: true } : {}),
          ...(cfcWriteFloor !== undefined ? { cfcWriteFloor } : {}),
          ...(started.preferredProfileSpace !== undefined
            ? { preferredProfileSpace: started.preferredProfileSpace }
            : {}),
          ...(started.profileSuggestion !== undefined
            ? { profileSuggestion: started.profileSuggestion }
            : {}),
        }).catch(async (error) => {
          await client.terminate();
          throw error;
        });
        return new MultiRuntimeSession(started.label, started.identity, client);
      };
      if (!options.parkedStart) {
        for (const spec of specs) sessions.push(await startSession(spec));
      }

      // A throwaway bootstrap worker creates the piece, then every test
      // session opens it BY ID from storage. This mirrors production: each
      // client loads the pattern through a verified load (required for
      // trusted-action CFC writes), and no session holds special in-memory
      // compile state.
      bootstrap = new WorkerClient("bootstrap");
      await bootstrap.call("init", {
        identity: owner.keyPair,
        spaceDid,
        apiUrl,
        diagnostics: options.diagnostics === true,
        watchPaths: options.watchPaths as FabricValue,
        cfc: cfcFor(specs[0]),
        ...(options.cfcWriteFloor !== undefined
          ? { cfcWriteFloor: options.cfcWriteFloor }
          : {}),
      });
      const { pieceId } = await bootstrap.call("createPiece", {
        programPath: options.programPath,
        rootPath: options.rootPath,
        dataFilePaths: options.dataFilePaths,
        input: options.input,
      }) as { pieceId: string };
      await bootstrap.dispose();
      await bootstrap.terminate();
      bootstrap = undefined;

      if (options.parkedStart && options.fileStore && server) {
        await proxy?.close();
        proxy = undefined;
        await server.close();
        server = undefined;
        server = options.parkedStart.separateProcess
          ? await startParkedMemoryProcess({
            store: options.fileStore.href,
            aclMode,
            namesInstances: namesInstances(),
          })
          : await startLocal();
        if (serverExecutionOn) {
          releasePatternEnvironment();
          releasePatternEnvironment = claimPatternEnvironment(server.url);
        }
        const path = await Deno.realPath(
          fromFileUrl(resolveSpaceStoreUrl(options.fileStore, spaceDid)),
        );
        const serverPid = server.pid ?? Deno.pid;
        const open = await openSpaceFiles(path, serverPid);
        if (open.length) {
          throw new Error(`Space is still open: ${open.join(", ")}`);
        }
        await options.parkedStart.verified?.(path, serverPid);
        proxy = options.socketDelay
          ? DelayProxy.start(server.url, options.socketDelay)
          : undefined;
        apiUrl = (proxy?.url ?? server.url).href;
        for (const spec of specs) sessions.push(await startSession(spec));
      }

      for (const session of sessions) {
        await session.client().call("openPiece", { pieceId });
      }

      // A server the harness cannot see into, or one whose serving loop runs
      // behind its storage, has consequences still to arrive once it is idle.
      return new MultiRuntimeHarness(
        sessions,
        spaceDid,
        pieceId,
        server,
        server === undefined || serverExecutionOn,
        releasePatternEnvironment,
        startSession,
        proxy,
      );
    } catch (error) {
      await bootstrap?.terminate();
      for (const session of sessions) {
        await session.disposeSession().catch(() => {});
      }
      await proxy?.close().catch(() => {});
      await server?.close().catch(() => {});
      releasePatternEnvironment();
      throw error;
    }
  }

  session(label: string): MultiRuntimeSession {
    const session = this.sessions.find((s) => s.label === label);
    if (!session) {
      throw new Error(`No session labeled "${label}"`);
    }
    return session;
  }

  /**
   * Starts a session in a runtime of its own and opens the piece in it, as a
   * client starting after the others does: it holds nothing of the piece and
   * reads all of it from storage. Its label must be one no session holds or
   * is starting under. Throws, and starts nothing, when the space's access list
   * does not admit its identity, as it did when the harness was made or as a
   * grant since has.
   */
  async addSession(
    spec: string | MultiRuntimeSessionSpec,
  ): Promise<MultiRuntimeSession> {
    const label = typeof spec === "string" ? spec : spec.label;
    if (
      this.#startingLabels.has(label) ||
      this.sessions.some((session) => session.label === label)
    ) {
      throw new Error(`A session labeled "${label}" already exists`);
    }
    this.#startingLabels.add(label);
    try {
      const session = await this.#startSession(spec);
      try {
        await session.client().call("openPiece", { pieceId: this.pieceId });
      } catch (error) {
        await session.disposeSession().catch(() => {});
        throw error;
      }
      this.sessions.push(session);
      return session;
    } finally {
      this.#startingLabels.delete(label);
    }
  }

  /**
   * Disposes the session labeled `label`, as a client that closes, and drops
   * it from the sessions `settle()` drives.
   */
  async closeSession(label: string): Promise<void> {
    const session = this.session(label);
    this.sessions.splice(this.sessions.indexOf(session), 1);
    await session.disposeSession();
  }

  /**
   * The serving loop's counters as it last reported them, from the loop the
   * harness hosts; none when the harness hosts no loop.
   */
  servingStats(): ServingLoopStats | undefined {
    return this.#server?.host?.stats();
  }

  /**
   * What the serving loop's realm logged: the loop the harness hosts, where
   * it runs, which is this process when the loop runs on its main thread and
   * the worker when it runs there, and this process when the harness hosts
   * no loop.
   */
  servingDiagnostics(): Promise<ServingLoopDiagnostics> {
    return this.#server?.host?.diagnostics() ?? Promise.resolve({
      loggerCounts: getLoggerCountsBreakdown(),
      timingStats: getTimingStatsBreakdown(),
    });
  }

  /**
   * Let all runtimes finish local work and exchange pending sync traffic. Each
   * round is one full cross-runtime hop, driven by real completion signals
   * rather than a timer:
   *
   * 1. Every runtime settles its own reactivity and flushes its pending commits
   *    to the server (`session.idle`).
   * 2. The in-process server drains: it applies every commit it has received
   *    and sends all pending subscription fan-out (`server.idle`).
   * 3. Every runtime forces an ordered-after round trip on its open space
   *    connections (`session.barrier`). Because a WebSocket delivers a
   *    connection's frames in order, the fan-out the server just sent has been
   *    received and applied by the time each round trip's response returns.
   * 4. Every runtime settles again, so a foreign write that just arrived and
   *    re-derives local cells has its recompute run before this round ends.
   *
   * Step 2 covers storage and not a serving loop. Under the ON posture a
   * serving loop — the self-hosted one, or a toolshed's when `apiUrl` was
   * passed — processes this harness's event appends asynchronously, and a
   * toolshed offers no handle for step 2 at all. A fixed round count of
   * idle/barrier hops races that drain (a 40-event pipelined storm needs
   * ~2–3 s of server time while 20 rounds complete in well under a second,
   * so the assert read a mid-drain head). So those harnesses add a wait to
   * step 2: until every event each session fired has its terminal
   * consequence ARRIVED back at that session (speculation.md §4 step 2 — the
   * overlay's outstanding-intent set empties exactly then). CAVEAT: this
   * covers FIRST-ORDER consequences only — a server-side cascade child (an
   * event a served handler itself emits) is no session's intent and commits
   * in a LATER wave, outside the wait; cascades ride the ordinary barrier
   * rounds, so a test asserting on cascade results still needs enough rounds
   * (or `settleUntil()`, or `waitFor()` against a toolshed). The wait has no
   * budget, so a drain that is slow but healthy still completes before the
   * caller's next read. It runs under the shared stuck-condition net, so a
   * consequence that never arrives fails the call with an error naming the
   * session, rather than hanging the run. The barrier then pulls each replica
   * to a head ≥ every first-order consequence commit. The wait returns at once
   * where there is no overlay and so no outstanding intent, as on an
   * OFF-posture toolshed.
   *
   * After `rounds` rounds, those harnesses run more for as long as a session
   * still has an event awaiting its consequence. A round's step 4 runs the
   * reactions to what its barrier delivered, and one of them can fire an
   * event, whose consequence the caller's next read would otherwise race.
   */
  async settle(rounds = 2): Promise<void> {
    for (let i = 0; i < rounds; i++) await this.#settleRound();
    while (await this.#anyEventOutstanding()) await this.#settleRound();
  }

  /**
   * Settle, then resolve once `predicate` holds, settling again and asking
   * again each time the hosted server admits a commit.
   *
   * This is the wait for state the serving loop writes on its own account,
   * which `settle()` does not cover because no session fired an event for
   * it: the surface a wish opens under server execution is one. The loop's
   * wave commits are admitted like any other commit, so the commit that
   * writes the state wakes the attempt that sees it. Requires an in-process
   * server.
   */
  async settleUntil(predicate: () => Promise<boolean>): Promise<void> {
    if (this.#server?.server === undefined) {
      throw new Error("settleUntil() needs an in-process server");
    }
    await awaitAdmitted(this.#server.server, async () => {
      await this.settle();
      return await predicate();
    });
  }

  /**
   * Runs `during`, and returns every commit the hosted server admitted while
   * it ran, oldest first: the sessions' own and the serving loop's alike.
   * Requires an in-process server.
   */
  async admittedCommitsDuring(
    during: () => Promise<void>,
  ): Promise<AdmittedCommitNotice[]> {
    if (this.#server?.server === undefined) {
      throw new Error("admittedCommitsDuring() needs an in-process server");
    }
    const admitted: AdmittedCommitNotice[] = [];
    const stopWatching = this.#server.server.watchAdmittedCommits((notice) => {
      admitted.push(notice);
    });
    try {
      await during();
    } finally {
      stopWatching();
    }
    return admitted;
  }

  /**
   * Poll until `predicate` resolves truthy, settling between attempts.
   * Use for assertions about state that must cross runtimes. Gives up at the
   * first attempt made once `timeout` has passed; a settle in progress then
   * runs to its end, and the attempt after it is the last.
   */
  async waitFor(
    description: string,
    predicate: () => Promise<boolean> | boolean,
    { timeout = DEFAULT_TIMEOUT_MS }: { timeout?: number } = {},
  ): Promise<void> {
    const startedAt = Date.now();
    let lastError: unknown;
    while (true) {
      try {
        if (await predicate()) return;
      } catch (error) {
        lastError = error;
      }
      if (Date.now() - startedAt >= timeout) break;
      await this.settle(1);
    }
    throw new Error(
      `Timed out waiting for: ${description}` +
        (lastError ? ` (last error: ${lastError})` : ""),
    );
  }

  async dispose(): Promise<void> {
    for (const session of this.sessions) {
      await session.disposeSession().catch((error) => {
        console.warn(`Failed to dispose session "${session.label}":`, error);
      });
    }
    try {
      await this.#proxy?.close();
    } finally {
      try {
        await this.#server?.close();
      } finally {
        this.#releasePatternEnvironment();
      }
    }
  }

  /**
   * Drop every worker without asking it to shut down first, for a caller that
   * has no `await` to spend — a process-exit listener, which Deno runs
   * synchronously. `dispose()` is the ordinary path and says goodbye properly;
   * this one exists so a harness held for the life of a process is still
   * released deterministically. The child server closes when its control pipe
   * reaches EOF. The harness also releases its pattern environment claim.
   */
  terminate(): void {
    for (const session of this.sessions) void session.client().terminate();
    const proxyClosed = this.#proxy?.close() ?? Promise.resolve();
    void proxyClosed.finally(() => {
      if (this.#server?.pid !== undefined) return this.#server.close();
    }).catch(console.error);
    this.#releasePatternEnvironment();
  }

  /** Helper for `settle()`, which runs one of its rounds. */
  async #settleRound(): Promise<void> {
    await Promise.all(this.sessions.map((session) => session.idle()));
    await this.#server?.idle();
    if (this.#awaitsServedConsequences) {
      await Promise.all(
        this.sessions.map((session) =>
          withStuckNet(
            session.awaitEventConsequences(),
            `settle(): the consequence of every event session ` +
              `"${session.label}" fired`,
          )
        ),
      );
    }
    await Promise.all(this.sessions.map((session) => session.barrier()));
    await Promise.all(this.sessions.map((session) => session.idle()));
  }

  /**
   * Helper for `settle()`, which says whether a session has fired an event
   * whose consequence has yet to arrive back at it. Always `false` on a
   * harness that does not wait for served consequences.
   */
  async #anyEventOutstanding(): Promise<boolean> {
    if (!this.#awaitsServedConsequences) return false;
    const counts = await Promise.all(
      this.sessions.map((session) => session.outstandingEventCount()),
    );
    return counts.some((count) => (count ?? 0) > 0);
  }
}
