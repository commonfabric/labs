/**
 * Private Mode A toolshed endpoints. The authenticated router link carries
 * proof control; single-use ticketed sockets carry one client's Memory data.
 */

// deno-lint-ignore no-external-import -- The diagnostics' event-loop markers use Node's immediate queue.
import { clearImmediate, setImmediate } from "node:timers";
// deno-lint-ignore no-external-import -- The runtime's native gzip compresses outgoing bodies.
import { gzipSync } from "node:zlib";

// @ts-types="@types/ws"
import WebSocket from "ws";

import { sha256 } from "@commonfabric/content-hash";
import {
  type FabricPlainObject,
  type FabricValue,
  isFabricPlainObject,
} from "@commonfabric/data-model";
import { type Identity, isCanonicalEd25519DID } from "@commonfabric/identity";
import { isPlainObject } from "@commonfabric/js-values/types";

import {
  encodeMemoryBoundary,
  parseMemoryProtocolFlags,
  type ServerMessage,
} from "../v2.ts";
import {
  MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
  type MemoryCompressionControlMessage,
} from "./message-compression.ts";
import {
  compressRoutedPayload,
  decodeRoutedFrameAsync,
  isRoutedIdentifier,
  parseRoutedJson,
  ROUTED_DEFAULT_SLOT_LIMIT,
  ROUTED_FRAME_BOUNDS,
  ROUTED_HOLDINGS_LIMIT,
  ROUTED_LARGE_FRAME_BOUNDS,
  ROUTED_PART_BYTES,
  ROUTED_QUEUE_LIMIT,
  ROUTED_RAW_LIMIT,
  routedDeclaredExpansion,
  routedFlags,
  routedIdentifier,
  routedObject,
} from "./routed-parser.ts";
import {
  equalRoutedBytes,
  readRoutedBase64,
  readRoutedHex,
  readRoutedProof,
  requireRouted,
  routedHex,
  type RoutedProof,
  RoutedReader,
  type RoutedStatement,
  RoutedWriter,
  verifyRoutedProof,
  verifyRoutedRecord,
} from "./routed-wire.ts";
import type { RoutedEpochStore } from "./routed-epochs.ts";
import {
  decodeRouterHeader,
  decodeRouterRecord,
  ROUTER_BODY_LIMIT,
  ROUTER_MAX_REQUEST_ORDINAL,
  ROUTER_PROTOCOL_VERSION,
  RouterAssembler,
  routerRoute,
  RouterSender,
  type RouterSenderEvent,
  type RouterSenderSnapshot,
} from "./router-protocol.ts";
import type { Server } from "./server.ts";
import { carriesOnlySessionOpenProofs } from "./session-open-auth.ts";
import { serverMessageSync } from "./message-parts.ts";

type Backend = ReturnType<Server["connectRouted"]>;

/** Payload-free progress of one private control request. */
interface ControlProgress {
  /** Link-local sequence. */
  sequence: number;

  /** Control operation number. */
  opcode: number;

  /** Context identifier, when its control envelope contains one. */
  context?: string;

  /** Receipt time for correlation with remote journals. */
  receivedWallMs: number;

  /** Receipt on the monotonic clock used for durations. */
  receivedAt: number;

  /** Start of the serialized chain entry. */
  startedAt?: number;

  /** Completion of the handler, including a refused operation. */
  handledAt?: number;

  /** Submission of the response to the socket. */
  writeStartedAt?: number;

  /** Successful or failed write callback time. */
  writtenAt?: number;

  /** Whether this operation has stopped retaining diagnostic episode credit. */
  finished?: boolean;

  /** Whether the response write or control envelope failed. */
  failed?: boolean;
}

/** Bounded control timing, independent of control execution and socket cleanup. */
export class RoutedControlDiagnostics {
  #history: ControlProgress[] = [];
  #active = 0;
  #closed = false;
  #turn: ReturnType<typeof setImmediate> | undefined;
  #opportunity:
    | { scheduledAt: number; executedAt?: number; delayMs?: number }
    | undefined;
  #emit: (record: Record<string, unknown>) => void;
  #now: () => number;
  #wall: () => number;

  /** Constructs an instance with clocks and a bounded metadata sink. */
  constructor(
    emit: (record: Record<string, unknown>) => void,
    now = () => performance.now(),
    wall = () => Date.now(),
  ) {
    this.#emit = emit;
    this.#now = now;
    this.#wall = wall;
  }

  /** Pending event-loop marker, for testing actual cancellation. */
  get accessForTestingOnly(): {
    readonly turn: ReturnType<typeof setImmediate> | undefined;
  } {
    return { turn: this.#turn };
  }

  /** Records receipt without retaining the frame or its proof. */
  receive(sequence: number, opcode: number, context?: string): ControlProgress {
    const entry: ControlProgress = {
      sequence,
      opcode,
      ...(context === undefined ? {} : { context }),
      receivedWallMs: this.#wall(),
      receivedAt: this.#now(),
    };
    if (this.#closed) return entry;
    this.#history.push(entry);
    if (this.#history.length > 16) this.#history.shift();
    if (this.#active++ === 0) {
      const opportunity = { scheduledAt: this.#now() };
      this.#opportunity = opportunity;
      // `close()` and the last `finish()` clear the immediate, so it runs
      // only while the diagnostics are open.
      this.#turn = setImmediate(() => {
        this.#turn = undefined;
        const executedAt = this.#now();
        this.#opportunity = {
          ...opportunity,
          executedAt,
          delayMs: executedAt - opportunity.scheduledAt,
        };
      });
    }
    return entry;
  }

  /** Records chain entry and reports a slow queue delay. */
  start(entry: ControlProgress | undefined): void {
    if (entry === undefined || this.#closed) return;
    entry.startedAt = this.#now();
    this.#slow(entry, "queue", entry.startedAt - entry.receivedAt);
  }

  /** Records handler completion and reports a slow handler. */
  handled(entry: ControlProgress | undefined): void {
    if (entry === undefined || this.#closed) return;
    entry.handledAt = this.#now();
    this.#slow(
      entry,
      "handle",
      entry.handledAt - (entry.startedAt ?? entry.receivedAt),
    );
  }

  /** Records submission without changing the response's transport ordering. */
  writing(entry: ControlProgress | undefined): void {
    if (entry !== undefined && !this.#closed) {
      entry.writeStartedAt = this.#now();
    }
  }

  /** Records the socket callback or a failed control entry, once. */
  finish(entry: ControlProgress | undefined, failed = false): void {
    if (entry === undefined || entry.finished || this.#closed) return;
    if (entry.writeStartedAt !== undefined) entry.writtenAt = this.#now();
    entry.finished = true;
    entry.failed = failed;
    if (entry.writeStartedAt !== undefined && entry.writtenAt !== undefined) {
      this.#slow(entry, "write", entry.writtenAt - entry.writeStartedAt);
    }
    if (--this.#active === 0 && this.#turn !== undefined) {
      clearImmediate(this.#turn);
      this.#turn = undefined;
    }
  }

  /** Returns a write observer retaining only bounded progress metadata. */
  completion(
    entry: ControlProgress | undefined,
  ): (error?: Error | null) => void {
    return (error) => this.finish(entry, error != null);
  }

  /** Emits the bounded history and cancels its event-loop marker at local close. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    if (this.#turn !== undefined) clearImmediate(this.#turn);
    this.#turn = undefined;
    this.#report({
      event: "routed-control-progress",
      phase: "close",
      at: this.#now(),
      wallMs: this.#wall(),
      active: this.#active,
      history: this.#history.map((entry) => ({ ...entry })),
    });
    this.#active = 0;
  }

  /** Emits only threshold-crossing phase completions. */
  #slow(entry: ControlProgress, phase: string, elapsedMs: number): void {
    if (elapsedMs > 500) {
      this.#report({
        event: "routed-control-progress",
        phase,
        elapsedMs,
        entry: { ...entry },
        history: this.#history.map((item) => ({ ...item })),
      });
    }
  }

  /** Keeps a failing diagnostic sink from changing control or cleanup behavior. */
  #report(record: Record<string, unknown>): void {
    try {
      this.#emit({
        ...record,
        opportunity: this.#opportunity === undefined
          ? undefined
          : { ...this.#opportunity },
      });
    } catch { /* Diagnostic sinks cannot interrupt cleanup. */ }
  }
}

/** Socket-owned work, independent of the closing handshake's completion. */
type DataSocketLifecycle = {
  /** Releases a dispatch held at the high mark and the incomplete input reservation. */
  cancel(): void;

  /** Input bytes reserved by assembly and queued or active requests. */
  readonly pendingBytes: number;

  /** Reserved bytes belonging to the incomplete logical input body. */
  readonly assemblingBytes: number;

  /** Expanded UTF-8 bytes of the bodies being decoded or in their turns. */
  readonly expandedBytes: number;

  /** Logical output bytes retained by the sender. */
  readonly outputBytes: number;

  /**
   * Whether retained output reached the high mark and has not yet fallen
   * below the low mark, holding reads of new requests and their dispatch.
   */
  readonly outputPaused: boolean;

  /** Completion of all requests queued at the time of the read. */
  readonly settled: Promise<void>;
};

/** Cleanup attached only to this module's routed data sockets; keys are weak. */
const dataSocketLifecycles = new WeakMap<WebSocket, DataSocketLifecycle>();

/** Control markers canceled at local closure, before the transport closes. */
const controlSocketDiagnostics = new WeakMap<
  WebSocket,
  RoutedControlDiagnostics
>();
type Grant = { statement: RoutedStatement; digest: string };
/** One session's quota use: its watch IDs and views, and its holdings. */
type Usage = { principal: string; count: number; holdings: number };
/** Sessions, watches and holdings summed over the sessions of a scope. */
type Totals = { sessions: number; watches: number; holdings: number };
const NO_USAGE: Readonly<Totals> = { sessions: 0, watches: 0, holdings: 0 };

/**
 * The runtime's native gzip at level 1 for outgoing bodies, about nine times
 * faster than the JavaScript default on the thread that serves every socket.
 */
const nativeGzip = (bytes: Uint8Array): Uint8Array =>
  gzipSync(bytes, { level: 1 });

/** Authorized session identity and the quota mirrors its enabled limits need. */
type RoutedSession = {
  /** Space whose backend owns the session. */
  space: string;

  /** Principal whose grant authorized the session. */
  principal: string;

  /** Watch IDs, present only when a watch quota needs them. */
  watches?: Set<string>;

  /** Declared holdings count, present only when a holdings quota needs it. */
  holdings?: number;

  /** View count, present only when a view or aggregate watch quota needs it. */
  views?: number;

  /**
   * The watch set the session is staging in parts, as the Memory server
   * holds it, while a watch, view or holdings quota needs its counts: the
   * parts it took, its watch IDs when those are mirrored, and its holdings
   * and views when a part named them. The session's usage counts it from its
   * first part; see `#attachData`.
   */
  staged?: RoutedStagedSet;
};

/** A session's watch set staged in parts; see `RoutedSession.staged`. */
type RoutedStagedSet = {
  stage: string;
  parts: number;
  watches?: Set<string>;
  holdings?: number;
  views?: number;
};

/** Fixed audit categories; no socket or backend error text is retained. */
type CloseReason =
  | "router-revoked"
  | "ownership-fenced"
  | "host-close"
  | "control-context-close"
  | "proof-denied"
  | "control-link-replaced"
  | "control-peer-close"
  | "control-socket-error"
  | "control-frame-invalid"
  | "control-queue-limit"
  | "control-protocol"
  | "data-peer-close"
  | "data-socket-error"
  | "data-queue-limit"
  | "data-protocol"
  | "duplicate-request"
  | "request-cap"
  | "backend-failure"
  | "output-limit"
  | "socket-send-failure";

/** Output admission operands captured before the failing socket closes. */
type OutputLimit = {
  /** Encoded payload bytes in the attempted send. */
  readonly frameBytes: number;

  /**
   * Larger of socket-buffered and retained logical bytes at admission. The
   * retained bytes leave out parts of split syncs (for a part, they are the
   * parts retained) and bodies waiting beyond the bound, which
   * `overflowBytes` reports.
   */
  readonly bufferedBytes: number;

  /**
   * The bound that refused the send: the most one message to the client may
   * take (`ROUTED_RAW_LIMIT`, or `ROUTER_BODY_LIMIT` for a client that
   * negotiated `routedLargeMessagesV1`), both for a message too large to
   * send alone and, on a data socket, for one without room under its bound
   * that finds the room beyond it taken (bounding `overflowBytes` plus the
   * attempted payload bytes); on a control socket,
   * `limits.outputBytesPerSocket`, the bound on `bufferedBytes` plus the
   * attempted payload bytes.
   */
  readonly limitBytes: number;

  /** Private socket whose output exceeded the bound. */
  readonly endpoint: "data" | "control";

  /**
   * On a data socket refused for want of room, the bytes it held beyond its
   * bound in the room for one message its client takes, where a message
   * without room under the bound waits: the bodies retained there and any
   * unflushed socket bytes past the bound.
   */
  readonly overflowBytes?: number;

  /**
   * `single-message` when the message exceeds the most one message to the
   * client may take, which no socket may send; `queued-output` when it would
   * fit alone but neither behind the output the socket already retains nor
   * in the room beyond the bound, which other output waiting there takes;
   * `sync-parts` likewise for a part of a split sync, whose bound is on the
   * parts the socket retains, eight times `limits.outputBytesPerSocket`.
   */
  readonly classification: "single-message" | "queued-output" | "sync-parts";

  /** Structured message kind, when the sender has a Memory message. */
  readonly messageType?: ServerMessage["type"] | "memory.compression";

  /** Bounded private data-output history, captured before close clears state. */
  readonly diagnostics?: RoutedOutputSnapshot;
};

/** Bounded envelope identifiers; no application payload or error text. */
type OutputSource = {
  /** Relationship between the outgoing message and the dispatched request. */
  readonly kind: "request" | "push" | "unattributed-response";

  /** Outgoing Memory message kind. */
  readonly messageType: string;

  /** Originating request kind when its identifier matches the active dispatch. */
  readonly requestType?: string;

  /** Envelope identifiers, each truncated to 256 characters. */
  readonly requestId?: string;

  /** Routed space identifier, truncated to 256 characters. */
  readonly space?: string;

  /** Routed session identifier, truncated to 256 characters. */
  readonly sessionId?: string;
};

/** One fixed-size output observation, retained in a sixteen-entry history. */
type OutputSample = {
  /** Monotonic observation time in milliseconds. */
  readonly at: number;

  /** Transition responsible for the observation. */
  readonly event: RouterSenderEvent | "high-water" | "recovered" | "event-loop";

  /** Socket bytes, separate from the sender's logical accounting. */
  readonly socketBytes: number;

  /** Sender counters and ages at the transition. */
  readonly sender: RouterSenderSnapshot;

  /** Source of an enqueue, absent on transport-only transitions. */
  readonly source?: OutputSource;
};

/** Data-output operands and event-loop evidence belonging to one refusal. */
type RoutedOutputSnapshot = {
  /** Socket bytes at refusal, before close mutates its accounting. */
  readonly socketBytes: number;

  /** Logical queue state and lifetime completion counters. */
  readonly sender: RouterSenderSnapshot;

  /** Source of the refused message. */
  readonly attemptedSource: OutputSource;

  /** Current high-water episode's single event-loop opportunity marker. */
  readonly eventLoop: {
    /** Elapsed time since retained output first crossed half the limit. */
    readonly ageMs: number;

    /** Whether the scheduled immediate ran before this snapshot. */
    readonly executed: boolean;

    /** Delay until execution, or null while the immediate is pending. */
    readonly executedAfterMs: number | null;
  } | null;

  /** Most recent sixteen transitions; all entries contain only bounded metadata. */
  readonly history: readonly OutputSample[];

  /** Failure-only canonical sizes of bounded result and sync projections. */
  readonly messageSizes?: OutputSizeBreakdown;
};

/** One size measurement; identifiers and paths contain at most 256 characters. */
type OutputSizeEntry = {
  /** Structured field path, never a document's value. */
  readonly path: string;

  /** Standalone canonical encoding size, including its format prefix. */
  readonly encodedBytes: number;

  /** Document ID when measuring an upsert's document. */
  readonly id?: string;
};

/** Bounded failure-only size attribution, with explicit incomplete-scan markers. */
type OutputSizeBreakdown = {
  /** Whether measurement ran, or was skipped to bound work or preserve failure. */
  readonly status: "measured" | "frame-too-large" | "unavailable";

  /** Up to eight largest measured entries in each category. */
  readonly fields?: readonly OutputSizeEntry[];

  /** Largest measured sync documents, without their values. */
  readonly documents?: readonly OutputSizeEntry[];

  /** Largest measured schema-table entries, without their schemas. */
  readonly schemas?: readonly OutputSizeEntry[];

  /** Number of result fields, upserts and table entries inspected. */
  readonly scannedEntries?: number;

  /** Whether the entry or encoded-byte work budget ended a scan early. */
  readonly truncated?: boolean;
};

/**
 * Measures disjoint result fields and sync contributions only after refusal.
 * Each category retains eight entries. Frames above the raw limit are skipped;
 * at most `min(frameSlots ?? 256, 256)` entries and two raw limits of encoded
 * bytes are processed. A final encode can add at most one frame's worth of work.
 * Standalone encodings include their own format prefix, so these are not additive
 * wire sizes.
 */
export function outputSizeBreakdown(
  message: ServerMessage | MemoryCompressionControlMessage,
  frameBytes: number,
  frameSlots: number | null,
): OutputSizeBreakdown {
  if (frameBytes > ROUTED_RAW_LIMIT) return { status: "frame-too-large" };
  try {
    const fields: OutputSizeEntry[] = [];
    const documents: OutputSizeEntry[] = [];
    const schemas: OutputSizeEntry[] = [];
    let scannedEntries = 0;
    let encodedBytes = 0;
    let truncated = false;
    const entryLimit = Math.min(frameSlots ?? 256, 256);

    /** Checks the remaining measurement budget and marks an incomplete scan. */
    const available = (): boolean => {
      const result = scannedEntries < entryLimit &&
        encodedBytes < 2 * ROUTED_RAW_LIMIT;
      if (!result) truncated = true;
      return result;
    };

    /** Retains only the largest eight independent canonical measurements. */
    const measure = (
      entries: OutputSizeEntry[],
      path: string,
      value: FabricValue,
      id?: string,
    ): void => {
      const size = new TextEncoder().encode(encodeMemoryBoundary(value)).length;
      encodedBytes += size;
      entries.push({
        path: path.slice(0, 256),
        encodedBytes: size,
        ...(id === undefined ? {} : { id: id.slice(0, 256) }),
      });
      entries.sort((a, b) => b.encodedBytes - a.encodedBytes);
      if (entries.length > 8) entries.pop();
    };
    const result = message.type === "response"
      ? message.ok
      : message.type === "session/effect"
      ? message.effect
      : undefined;
    const path = message.type === "response" ? "ok" : "effect";
    if (!isFabricPlainObject(result)) {
      if (result !== undefined) {
        scannedEntries++;
        measure(fields, path, result);
      }
      return {
        status: "measured",
        fields,
        documents,
        schemas,
        scannedEntries,
        truncated,
      };
    }
    const record: FabricPlainObject = result;
    for (const key of Object.keys(record)) {
      if (!available()) break;
      scannedEntries++;
      measure(fields, `${path}.${key}`, record[key]);
    }
    const sync = message.type === "session/effect" ? record : record.sync;
    const syncPath = message.type === "session/effect" ? path : `${path}.sync`;
    if (isFabricPlainObject(sync)) {
      if (Array.isArray(sync.upserts)) {
        for (let i = 0; i < sync.upserts.length; i++) {
          if (!available()) break;
          scannedEntries++;
          const upsert = sync.upserts[i];
          if (isFabricPlainObject(upsert) && upsert.doc !== undefined) {
            measure(
              documents,
              `${syncPath}.upserts.${i}.doc`,
              upsert.doc,
              typeof upsert.id === "string" ? upsert.id : undefined,
            );
          }
        }
      }
      if (isFabricPlainObject(sync.schemaTable)) {
        for (const key of Object.keys(sync.schemaTable)) {
          if (!available()) break;
          scannedEntries++;
          measure(
            schemas,
            `${syncPath}.schemaTable.${key}`,
            sync.schemaTable[key],
          );
        }
      }
    }
    return {
      status: "measured",
      fields,
      documents,
      schemas,
      scannedEntries,
      truncated,
    };
  } catch {
    // Diagnostics must preserve the transport's original refusal even when a
    // structured value cannot be independently encoded.
    return { status: "unavailable" };
  }
}

/** Records queue growth and callbacks without changing transport scheduling. */
class RoutedOutputDiagnostics {
  #sender: RouterSender;
  #socketBytes: () => number;
  #history: OutputSample[] = [];
  #episode: { startedAt: number; executedAt?: number } | undefined;
  #immediate: ReturnType<typeof setImmediate> | undefined;

  /** Constructs an instance observing one private data socket's output. */
  constructor(sender: RouterSender, socketBytes: () => number) {
    this.#sender = sender;
    this.#socketBytes = socketBytes;
  }

  /** Records enqueues and high-water progress, with hysteresis at one quarter. */
  observe(event: RouterSenderEvent, source?: OutputSource): void {
    if (event === "close") {
      this.#cancel();
      return;
    }
    const bytes = this.#sender.bufferedBytes;
    if (this.#episode === undefined && bytes >= ROUTED_QUEUE_LIMIT / 2) {
      const episode: { startedAt: number; executedAt?: number } = {
        startedAt: performance.now(),
      };
      this.#episode = episode;
      this.#record("high-water");
      // Only `#cancel()` ends an episode, and it clears the immediate, so
      // the immediate runs during its own episode.
      this.#immediate = setImmediate(() => {
        this.#immediate = undefined;
        episode.executedAt = performance.now();
        this.#record("event-loop");
      });
      this.#immediate.unref();
    }
    if (event === "enqueue" || this.#episode !== undefined) {
      this.#record(event, source);
    }
    if (this.#episode !== undefined && bytes <= ROUTED_QUEUE_LIMIT / 4) {
      this.#record("recovered");
      this.#cancel();
    }
  }

  /** Returns a detached, bounded snapshot before a refusal closes the socket. */
  snapshot(attemptedSource: OutputSource): RoutedOutputSnapshot {
    const episode = this.#episode;
    return {
      socketBytes: this.#socketBytes(),
      sender: this.#sender.snapshot(),
      attemptedSource,
      eventLoop: episode === undefined ? null : {
        ageMs: performance.now() - episode.startedAt,
        executed: episode.executedAt !== undefined,
        executedAfterMs: episode.executedAt === undefined
          ? null
          : episode.executedAt - episode.startedAt,
      },
      history: this.#history.slice(),
    };
  }

  /** Records one immutable observation, evicting the oldest at capacity. */
  #record(event: OutputSample["event"], source?: OutputSource): void {
    if (this.#history.length === 16) this.#history.shift();
    this.#history.push({
      at: performance.now(),
      event,
      socketBytes: this.#socketBytes(),
      sender: this.#sender.snapshot(),
      ...(source === undefined ? {} : { source }),
    });
  }

  /** Cancels the episode's marker on recovery or socket close. */
  #cancel(): void {
    if (this.#immediate !== undefined) clearImmediate(this.#immediate);
    this.#immediate = undefined;
    this.#episode = undefined;
  }
}

/** Projects bounded routing fields from an already decoded envelope. */
function outputSource(
  route: Record<string, unknown>,
  request?: Record<string, unknown>,
): OutputSource {
  const matched = route.type === "response" && request !== undefined &&
    route.requestId === request.requestId;
  const origin = matched ? request : route;
  const fields: { requestId?: string; space?: string; sessionId?: string } = {};
  for (const key of ["requestId", "space", "sessionId"] as const) {
    if (typeof origin[key] === "string") {
      fields[key] = origin[key].slice(0, 256);
    }
  }
  return {
    kind: matched
      ? "request"
      : route.type === "response"
      ? "unattributed-response"
      : "push",
    messageType: typeof route.type === "string" ? route.type.slice(0, 64) : "",
    ...(matched && typeof request.type === "string"
      ? { requestType: request.type.slice(0, 64) }
      : {}),
    ...fields,
  };
}

type Context = {
  id: Uint8Array;
  /** `id` in hex, as the link names it. */
  idHex: string;
  flags: Uint8Array;
  spaces: Map<string, number>;
  /** Usage by session, and by each open in flight; see `#setUsage`. */
  usage: Map<string, Usage>;
  totals: Totals;
  /** Authorized sessions on the active data socket. */
  sessions?: Map<string, RoutedSession>;
  grants: Map<string, Grant>;
  released: Set<string>;
  /**
   * Unexpired statements this context accepted, by principal and challenge.
   * A released principal's are marked, and cannot admit it again.
   */
  accepted: Map<string, Accepted>;
  /** IDs of the unredeemed tickets issued for it. */
  tickets: Set<string>;
  backend?: Backend;
  socket?: WebSocket;
  closed: boolean;
  closeReason?: CloseReason;

  /** Output operands belonging to the first failure on the active socket. */
  outputLimit?: OutputLimit;
};
type Accepted = {
  principal: string;
  digest: string;
  exp: number;
  released: boolean;
};

/**
 * Capacity a toolshed admits from routers, from its Mode A policy config.
 * A context is one client connection's use of this toolshed through one
 * router; "router" counts everything one router link carries, and
 * "toolshed" everything this toolshed admits from every router. Watches and
 * holdings are summed over sessions. Each quota accepts `null` to disable
 * it independently, including the frame's JSON value count; the two request
 * bounds do not, as no request is unbounded.
 */
export interface RoutedHostLimits {
  /** Client contexts on one router link; at least the router's workers. */
  contextsPerLink: number | null;
  /**
   * Private sockets from every router: links, data sockets and handshakes.
   */
  sockets: number | null;
  /** Tickets issued and neither redeemed nor expired, from every router. */
  tickets: number | null;
  /** Principals authenticated in one context at once, as the router's own. */
  principalsPerContext: number | null;
  /**
   * Principals one context remembers. Unreleased principals remain for the
   * context's lifetime; released principals remain until their statements
   * expire. Creating a space proves its key here, so this also bounds the
   * creation keys awaiting release or expiry on one connection.
   */
  principalHistoryPerContext: number | null;
  /**
   * Unexpired client proofs one context holds: at least one for each
   * remembered principal and a renewal for each active one.
   */
  proofsPerContext: number | null;
  /**
   * Requests one context has unanswered on its data socket: at least the
   * router's per-connection requests in flight, which may all go to one
   * toolshed.
   */
  requestsPerContext: number | null;

  /** Distinct spaces authorized over a context's lifetime. */
  spacesPerContext: number | null;

  /** Simultaneous sessions and session-open reservations in one context. */
  sessionsPerContext: number | null;
  sessionsPerRouter: number | null;
  sessionsPerToolshed: number | null;
  sessionsPerPrincipal: number | null;
  watchesPerContext: number | null;
  watchesPerRouter: number | null;
  watchesPerToolshed: number | null;
  watchesPerPrincipal: number | null;
  /**
   * Watch IDs one session may hold; its views are counted separately. A
   * watch mutation that would leave a session with more is refused for
   * good. A client restores a session by sending its whole watch set in a
   * `session.watch.set`, staged in parts when it does not fit one frame
   * (`watchSetPartsV1`), so this need not be sized against `frameSlots`.
   * Must equal the router's `max_watches_per_session` (a check for the infra
   * preflight, as for `frameSlots`).
   */
  watchesPerSession: number | null;

  /** Views one session may hold, separately from its watch IDs. */
  viewsPerSession: number | null;

  /** Holdings entries one request may declare for its session. */
  holdingsPerSession: number | null;

  holdingsPerContext: number | null;
  holdingsPerRouter: number | null;
  holdingsPerToolshed: number | null;
  holdingsPerPrincipal: number | null;
  /**
   * JSON values in one frame a data socket receives, counted as the router
   * counts them: one per value, keys free. A frame over it closes the
   * socket. Must equal the router's `max_frame_slots` (a check for the infra
   * preflight). The router advertises it as `routerFrameSlots` in `hello.ok`
   * so clients apply the deployment's cap. `null` disables value counting;
   * byte, nesting and unambiguous-JSON checks remain active.
   */
  frameSlots: number | null;
  /**
   * Bytes of output one private socket may hold queued: the larger of its
   * retained logical bodies and its unflushed socket bytes, plus the message
   * being sent. A message without room under this bound waits beyond it,
   * behind the output retained, in a room of the most one message to its
   * client takes: `ROUTED_RAW_LIMIT` (8 MiB), or `ROUTER_BODY_LIMIT`
   * (64 MiB) for a client that negotiated `routedLargeMessagesV1`. While
   * output waits there, reads and dispatch of new requests pause; a message
   * that finds that room taken too is refused as `queued-output`. Retained
   * output at half this bound also pauses them, released when retained
   * output falls below a quarter of it and none waits beyond the bound, so a
   * slow reader is back-pressured before a response can exceed the bound.
   * The parts of split syncs are not counted here: they are bounded together
   * by eight times this bound, a part without room waits in the same room
   * beyond it, and the pause counts them. `null` disables both bounds and
   * leaves `ROUTED_RAW_LIMIT` (8 MiB) in its place for the marks; the ceiling
   * on one message always holds. At most `ROUTED_RAW_LIMIT`.
   */
  outputBytesPerSocket: number | null;
  /**
   * Largest request body a data socket takes, in the bytes its stream header
   * declares (a text body's UTF-8, or the routed compression envelope), and
   * the request credit window the toolshed grants on each data socket, so
   * the most declared bytes it holds for one socket's requests at once. A
   * header declaring more closes the socket. At least `ROUTED_QUEUE_LIMIT`
   * (4 MiB), so that every part of a watch set staged in parts fits it, and
   * at most `ROUTER_BODY_LIMIT` (64 MiB). Must equal the router's `max_request_bytes` (a check for the
   * infra preflight), which the router advertises as `routerRequestBytes` in
   * `hello.ok` so clients send nothing larger.
   */
  requestBytes: number;
  /**
   * Largest UTF-8 size one request body expands to, and the bound on the
   * expanded bodies one data socket holds decoding or waiting for their turn.
   * A body expanding past it closes the socket. At least `requestBytes`, the
   * expanded size of a body sent uncompressed, and at most
   * `MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES` (256 MiB). Must equal the
   * router's `max_request_expanded_bytes` (a check for the infra preflight),
   * which the router advertises as `routerRequestExpandedBytes` in `hello.ok`.
   */
  requestExpandedBytes: number;
}

/** The limits that accept `null` to disable them. */
type RoutedHostQuota = Exclude<
  keyof RoutedHostLimits,
  "requestBytes" | "requestExpandedBytes"
>;

/** Numeric defaults for every quota and structural frame bound. */
type RoutedHostDefaults = Readonly<Record<keyof RoutedHostLimits, number>>;

/**
 * Sized for the proof of concept and a second router. Per-context limits
 * equal the router's per-connection ones, so a toolshed never refuses what
 * its router admitted to one connection. The router README's capacity
 * section has the load model, which inputs are measured and which assumed,
 * and how to size for other loads and router counts.
 */
export const DEFAULT_ROUTED_HOST_LIMITS: RoutedHostDefaults = {
  contextsPerLink: 512,
  sockets: 2048,
  tickets: 2048,
  principalsPerContext: 16,
  principalHistoryPerContext: 128,
  proofsPerContext: 160,
  requestsPerContext: 1024,
  spacesPerContext: 1200,
  sessionsPerContext: 1200,
  sessionsPerRouter: 8192,
  sessionsPerToolshed: 16384,
  sessionsPerPrincipal: 2400,
  watchesPerContext: 40960,
  watchesPerRouter: 262144,
  watchesPerToolshed: 524288,
  watchesPerPrincipal: 81920,
  watchesPerSession: 2048,
  viewsPerSession: 64,
  holdingsPerSession: ROUTED_HOLDINGS_LIMIT,
  holdingsPerContext: 327680,
  holdingsPerRouter: 2097152,
  holdingsPerToolshed: 4194304,
  holdingsPerPrincipal: 655360,
  frameSlots: ROUTED_DEFAULT_SLOT_LIMIT,
  outputBytesPerSocket: ROUTED_QUEUE_LIMIT,
  requestBytes: ROUTED_QUEUE_LIMIT,
  requestExpandedBytes: ROUTED_QUEUE_LIMIT,
};

/**
 * Applies partial overrides to the defaults. Quotas accept `null` to disable
 * enforcement; enabled values, and the request bounds, must be positive safe
 * integers. The request bounds keep to their ceilings and
 * `requestExpandedBytes` covers `requestBytes`. Enabled
 * per-context, per-router and per-toolshed limits nest, one session's
 * watch IDs fit its context's, a context's proofs cover its principal
 * history and a renewal for each active principal, and a link's contexts
 * can each hold a ticket. {@link routedHostLimitsFor}
 * checks the limits that depend on how many routers a toolshed admits.
 *
 * Comparisons involving a disabled quota are skipped, allowing an enabled
 * aggregate to bound a scope whose own quota is disabled.
 *
 * @throws If overrides are malformed or enabled limits are out of order.
 */
export function routedHostLimits(
  overrides: unknown = {},
): RoutedHostLimits {
  if (!isPlainObject(overrides)) throw new Error("invalid routed limits");
  const limits: RoutedHostLimits = { ...DEFAULT_ROUTED_HOST_LIMITS };
  for (const [key, value] of Object.entries(overrides)) {
    if (!isLimitKey(key)) requireLimit(false, key);
    else if (value === null && isQuotaKey(key)) limits[key] = null;
    else if (
      typeof value === "number" && Number.isSafeInteger(value) && value > 0
    ) limits[key] = value;
    else requireLimit(false, key);
  }
  for (const kind of ["sessions", "watches", "holdings"] as const) {
    const context = limits[`${kind}PerContext`],
      router = limits[`${kind}PerRouter`],
      toolshed = limits[`${kind}PerToolshed`],
      principal = limits[`${kind}PerPrincipal`];
    requireLimit(nestedLimit(context, router), `${kind}PerContext`);
    requireLimit(nestedLimit(router, toolshed), `${kind}PerRouter`);
    requireLimit(nestedLimit(principal, toolshed), `${kind}PerPrincipal`);
  }
  requireLimit(
    nestedLimit(limits.watchesPerSession, limits.watchesPerContext),
    "watchesPerSession",
  );
  requireLimit(
    nestedLimit(limits.principalsPerContext, limits.principalHistoryPerContext),
    "principalsPerContext",
  );
  requireLimit(
    limits.principalHistoryPerContext === null ||
      limits.principalsPerContext === null ||
      nestedLimit(
        limits.principalHistoryPerContext + limits.principalsPerContext,
        limits.proofsPerContext,
      ),
    "proofsPerContext",
  );
  requireLimit(nestedLimit(limits.contextsPerLink, limits.tickets), "tickets");
  requireLimit(
    nestedLimit(limits.outputBytesPerSocket, ROUTED_RAW_LIMIT),
    "outputBytesPerSocket",
  );
  requireLimit(
    limits.requestBytes >= ROUTED_QUEUE_LIMIT &&
      limits.requestBytes <= ROUTER_BODY_LIMIT,
    "requestBytes",
  );
  requireLimit(
    limits.requestExpandedBytes >= limits.requestBytes &&
      limits.requestExpandedBytes <= MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
    "requestExpandedBytes",
  );
  return limits;
}

/**
 * {@link routedHostLimits} for a toolshed that admits `routers` routers:
 * every router's contexts at once fit the sockets, with each link's own, and
 * the tickets.
 *
 * @throws As {@link routedHostLimits}, or if the limits do not fit `routers`.
 */
export function routedHostLimitsFor(
  overrides: unknown,
  routers: number,
): RoutedHostLimits {
  const limits = routedHostLimits(overrides);
  requireLimit(Number.isSafeInteger(routers) && routers > 0, "routers");
  requireLimit(
    limits.contextsPerLink === null ||
      nestedLimit(routers * (limits.contextsPerLink + 1), limits.sockets),
    "sockets",
  );
  requireLimit(
    limits.contextsPerLink === null ||
      nestedLimit(routers * limits.contextsPerLink, limits.tickets),
    "tickets",
  );
  return limits;
}

/** Whether `key` names a supported limit. */
function isLimitKey(key: string): key is keyof RoutedHostLimits {
  return Object.hasOwn(DEFAULT_ROUTED_HOST_LIMITS, key);
}

/** Whether `key`, a supported limit, accepts `null` to disable it. */
function isQuotaKey(key: keyof RoutedHostLimits): key is RoutedHostQuota {
  return key !== "requestBytes" && key !== "requestExpandedBytes";
}

/** Whether two enabled limits are in scope order. */
function nestedLimit(inner: number | null, outer: number | null): boolean {
  return inner === null || outer === null || inner <= outer;
}

/** Whether usage exceeds an enabled quota. */
function exceedsLimit(usage: number, limit: number | null): boolean {
  return limit !== null && usage > limit;
}

/** Throws a configuration error naming the limit that failed. */
function requireLimit(ok: boolean, field: string): void {
  if (!ok) throw new Error(`invalid routed limit: ${field}`);
}

/** Why the toolshed answered one request with a denial. */
type RefusalReason =
  | "session-limit"
  | "watch-limit"
  | "holdings-limit"
  | "frame-limit"
  | "session-not-held"
  | "staged-set-not-held"
  | "principal-expired"
  | "principal-not-held";
/**
 * Refusals that pass on their own, so the client holds the session: a
 * capacity refusal, or one for a grant that expired in flight. One past a
 * bound on what one session holds (`frame-limit`), or for a session, staged
 * set or principal the context no longer holds, is final.
 */
const RETRIABLE_REFUSALS: ReadonlySet<RefusalReason> = new Set([
  "session-limit",
  "watch-limit",
  "holdings-limit",
  "principal-expired",
]);

/** Why the toolshed refused a proof, which closes its context. */
type ProofRefusalReason =
  | "proof-limit"
  | "principal-limit"
  | "principal-history-limit";
class RoutedProofRefusal extends Error {
  constructor(readonly reason: ProofRefusalReason) {
    super(`Routed memory ${reason}`);
  }
}

type Link = {
  router: string;
  epoch: Uint8Array;
  /** `epoch` in hex, as the ledger names it. */
  epochHex: string;
  peer: string;
  socket: WebSocket;
  contexts: Map<string, Context>;
  /**
   * The live context holding each accepted statement, keyed as `accepted`
   * is: a statement serves one live context at a time. A context's entries
   * leave with it, and none outlive the link or a restart.
   */
  claims: Map<string, Context>;
  sequence: number;
  /** Payload-free control timing, canceled when the link starts closing. */
  progress: RoutedControlDiagnostics;
  closed: boolean;
  closeReason?: CloseReason;

  /** Output operands belonging to the first failure on the control socket. */
  outputLimit?: OutputLimit;
};
type Ticket = {
  id: string;
  context: Context;
  link: Link;
  expires: number;
};

/** Private listener policy, independent of toolshed HTTP or service grants. */
export interface RoutedHostOptions {
  server: Server;
  identity: Identity;
  deployment: string;
  /** Exact router identities and their network source addresses. */
  routers: ReadonlyMap<string, ReadonlySet<string>>;
  /** Synchronous authoritative ownership epoch, absent for unowned spaces. */
  ownership: (space: string) => number | undefined;
  /** Unix seconds; tests can drive the same verifier deterministically. */
  now?: () => number;
  /** Durable link epochs and router revocations, kept across restart. */
  epochs: RoutedEpochStore;
  /** Capacity, over {@link DEFAULT_ROUTED_HOST_LIMITS}. */
  limits?: Partial<RoutedHostLimits>;
}

/** Toolshed authority for authenticated router links and their Mode A tickets. */
export class RoutedMemoryHost {
  #options: RoutedHostOptions;
  #limits: RoutedHostLimits;
  /** Aggregate families with at least one enabled scope. */
  #countedKinds: (keyof Totals)[];
  #trackWatchIds: boolean;
  #trackViews: boolean;
  #trackHoldings: boolean;
  #links = new Map<string, Link>();
  /**
   * Tickets issued and not yet redeemed, oldest first; each expires 15 s
   * after issue. A ticket is removed when a data socket redeems it, when
   * its context closes, and by `#pruneTickets` once it has expired, so a
   * lookup still checks `expires`.
   */
  #tickets = new Map<string, Ticket>();
  #sockets = new Set<WebSocket>();

  #closed = false;
  #revoked = new Set<string>();
  /** Session usage per router, per principal and in all; see `#setUsage`. */
  #routerTotals = new Map<string, Totals>();
  #principalTotals = new Map<string, Totals>();
  #toolshedTotals: Totals = { ...NO_USAGE };

  /**
   * Requires enforced ACLs, explicit ACL documents (a space with no history
   * admits only its own DID, to write its genesis) and an engine-turn fence.
   */
  constructor(options: RoutedHostOptions) {
    requireRouted(
      options.server.options.acl?.mode === "enforce" &&
        options.server.options.ownsSpace !== undefined &&
        options.server.options.requireExplicitAcl === true,
    );
    requireRouted(
      options.deployment.length > 0 && options.deployment.length <= 256 &&
        options.routers.size <= 16,
    );
    for (const [router, peers] of options.routers) {
      requireRouted(
        isCanonicalEd25519DID(router) && peers.size > 0 && peers.size <= 4,
      );
      requireRouted(
        !options.server.options.acl?.serviceDids?.includes(router) &&
          !options.server.options.acl?.delegatingDids?.includes(router) &&
          (options.server.options.acl?.isDelegatingPeer?.(router) ??
              false) === false,
      );
    }
    this.#limits = routedHostLimitsFor(
      options.limits === undefined ? {} : options.limits,
      options.routers.size,
    );
    this.#countedKinds = (["sessions", "watches", "holdings"] as const)
      .filter((kind) =>
        (["Context", "Router", "Toolshed", "Principal"] as const).some(
          (scope) => this.#limits[`${kind}Per${scope}`] !== null,
        )
      );
    const countWatches = this.#countedKinds.includes("watches");
    this.#trackWatchIds = countWatches ||
      this.#limits.watchesPerSession !== null;
    this.#trackViews = countWatches || this.#limits.viewsPerSession !== null;
    this.#trackHoldings = this.#countedKinds.includes("holdings") ||
      this.#limits.holdingsPerSession !== null;
    this.#options = options;
  }

  /** Quota accounting and socket-owned work for checking cleanup and output holds. */
  get accessForTestingOnly(): {
    readonly routerTotals: ReadonlyMap<string, Totals>;
    readonly principalTotals: ReadonlyMap<string, Totals>;
    readonly toolshedTotals: Readonly<Totals>;
    readonly usageEntries: number;
    readonly watchMirrors: number;
    readonly mirroredWatchIds: number;
    readonly viewMirrors: number;
    readonly holdingMirrors: number;

    /** Live work owned by one of this host's admitted data sockets. */
    dataSocket(
      socket: WebSocket,
    ): Omit<DataSocketLifecycle, "cancel"> | undefined;
  } {
    let watchMirrors = 0,
      mirroredWatchIds = 0,
      viewMirrors = 0,
      holdingMirrors = 0;
    for (const link of this.#links.values()) {
      for (const context of link.contexts.values()) {
        for (const session of context.sessions?.values() ?? []) {
          if (session.watches !== undefined) {
            watchMirrors++;
            mirroredWatchIds += session.watches.size;
          }
          if (session.views !== undefined) viewMirrors++;
          if (session.holdings !== undefined) holdingMirrors++;
        }
      }
    }
    return {
      dataSocket: (socket) =>
        this.#sockets.has(socket)
          ? dataSocketLifecycles.get(socket)
          : undefined,
      routerTotals: this.#routerTotals,
      principalTotals: this.#principalTotals,
      toolshedTotals: this.#toolshedTotals,
      watchMirrors,
      mirroredWatchIds,
      viewMirrors,
      holdingMirrors,
      usageEntries: [...this.#links.values()].reduce(
        (count, link) =>
          count + [...link.contexts.values()].reduce(
            (count, context) => count + context.usage.size,
            0,
          ),
        0,
      ),
    };
  }

  /** Ends one router's links, tickets, contexts and sessions. */
  revokeRouter(router: string): void {
    this.#revoked.add(router);
    const link = this.#links.get(router);
    if (link !== undefined) this.#closeLink(link, "router-revoked");
    try {
      this.#options.epochs.revoke(router);
    } catch (error) {
      this.close();
      throw error;
    }
  }

  /** Revokes contexts whose ownership has been withdrawn or advanced. */
  fenceOwnership(): void {
    for (const link of this.#links.values()) {
      for (const context of [...link.contexts.values()]) {
        if (
          [...context.spaces].some(([space, epoch]) =>
            this.#options.ownership(space) !== epoch
          )
        ) this.#closeContext(link, context, "ownership-fenced");
      }
    }
  }

  /** Closes the private host and every socket it admitted or is negotiating. */
  close(): void {
    this.#closed = true;
    for (const link of [...this.#links.values()]) {
      this.#closeLink(link, "host-close");
    }
    for (const socket of this.#sockets) safeClose(socket);
    this.#sockets.clear();
  }

  /** Whether a network peer may enter the bounded private handshake. */
  acceptsPeer(peer: string): boolean {
    return !this.#closed &&
      !exceedsLimit(this.#sockets.size + 1, this.#limits.sockets) &&
      [...this.#options.routers].some(([router, peers]) =>
        !this.#revoked.has(router) && !this.#options.epochs.revoked(router) &&
        peers.has(peer)
      );
  }

  /** Admits a socket framed by the private listener, never Deno's fragment collector. */
  accept(socket: WebSocket, endpoint: string, peer: string): void {
    if (
      !this.acceptsPeer(peer) ||
      !["/memory/router-link", "/memory/router-data"].includes(endpoint)
    ) {
      safeClose(socket);
      return;
    }
    socket.binaryType = "arraybuffer";
    this.#sockets.add(socket);
    socket.addEventListener("close", () => this.#sockets.delete(socket), {
      once: true,
    });
    if (endpoint === "/memory/router-link") this.#attachLink(socket, peer);
    else this.#attachData(socket, peer);
  }

  #audit(
    link: Link,
    context: Context,
    verdict: string,
    space?: string,
    reason?: string,
    outputLimit?: OutputLimit,
  ): void {
    console.info(
      JSON.stringify({
        event: "routed-memory-verdict",
        router: link.router,
        context: context.idHex,
        toolshed: this.#options.identity.did(),
        space,
        verdict,
        reason,
        outputLimit,
      }),
    );
  }

  #now(): number {
    return this.#options.now?.() ?? Math.floor(Date.now() / 1000);
  }

  /**
   * Drops tickets that expired unredeemed. A closed context's tickets leave
   * with it, and a closed link closes its contexts.
   */
  #pruneTickets(): void {
    const now = this.#now();
    for (const [id, ticket] of this.#tickets) {
      if (ticket.expires > now) break;
      this.#tickets.delete(id);
      ticket.context.tickets.delete(id);
    }
  }

  /** Closes one context and drops the statements it accepted. */
  #closeContext(
    link: Link,
    context: Context,
    reason: CloseReason,
    outputLimit?: OutputLimit,
  ): void {
    if (context.closed) return;
    context.closed = true;
    this.#audit(
      link,
      context,
      "context-closed",
      undefined,
      context.closeReason ?? reason,
      context.closeReason === undefined ? outputLimit : context.outputLimit,
    );
    context.backend?.close();
    context.sessions?.clear();
    if (context.socket !== undefined) safeClose(context.socket);
    this.#clearUsage(link, context);
    context.grants.clear();
    for (const key of context.accepted.keys()) link.claims.delete(key);
    context.accepted.clear();
    link.contexts.delete(context.idHex);
    for (const id of context.tickets) this.#tickets.delete(id);
    context.tickets.clear();
  }

  #closeLink(link: Link, reason: CloseReason): void {
    if (link.closed) return;
    link.closed = true;
    link.progress.close();
    for (const context of [...link.contexts.values()]) {
      this.#closeContext(
        link,
        context,
        link.closeReason ?? reason,
        link.outputLimit,
      );
    }
    try {
      this.#options.epochs.retire(
        link.router,
        link.epochHex,
        this.#now(),
      );
    } catch {
      // The ledger latches unhealthy, so later admissions fail closed.
    }
    safeClose(link.socket);
    if (this.#links.get(link.router) === link) this.#links.delete(link.router);
  }

  #attachLink(socket: WebSocket, peer: string): void {
    const nonce = crypto.getRandomValues(new Uint8Array(32));
    const issued = this.#now();
    let link: Link | undefined;
    // Cleanup callbacks can follow a local failure on the same socket.
    let closeReason: CloseReason | undefined;
    let outputLimit: OutputLimit | undefined;
    const rememberClose = (reason: CloseReason, output?: OutputLimit): void => {
      if (closeReason === undefined) {
        closeReason = reason;
        outputLimit = output;
      }
      if (link !== undefined && link.closeReason === undefined) {
        link.closeReason = closeReason;
        link.outputLimit = outputLimit;
      }
    };
    let pendingBytes = 0;
    let pending = 0;
    let chain = Promise.resolve();
    const progress = new RoutedControlDiagnostics((record) => {
      console.info(
        JSON.stringify({
          ...record,
          router: link?.router,
          epoch: link?.epochHex,
          toolshed: this.#options.identity.did(),
        }),
      );
    });
    controlSocketDiagnostics.set(socket, progress);
    const deadline = setTimeout(() => safeClose(socket), 5000);
    queueMicrotask(() => {
      void new RoutedWriter("rph1").text(this.#options.identity.did()).fixed(
        nonce,
      ).time(issued)
        .blob(
          routedFlags({
            ...this.#options.server.memoryProtocolFlags(),
            connectionAuth: true,
            routedAuthV1: true,
            routedCompressionV1: true,
            routerEncodingNegotiation: true,
            routerRequestCredit: true,
          }, false),
        )
        .sign(this.#options.identity).then((bytes) =>
          sendBounded(
            socket,
            bytes,
            this.#limits.outputBytesPerSocket,
            rememberClose,
            "control",
          )
        ).catch(() => safeClose(socket));
    });
    socket.addEventListener("close", () => {
      clearTimeout(deadline);
      progress.close();
      controlSocketDiagnostics.delete(socket);
      if (link !== undefined) {
        this.#closeLink(link, closeReason ?? "control-peer-close");
      }
    }, { once: true });
    socket.addEventListener("error", () => {
      rememberClose("control-socket-error");
    }, { once: true });
    socket.addEventListener("message", (event: { data: unknown }) => {
      if (
        !(event.data instanceof ArrayBuffer) || event.data.byteLength > 4096 ||
        ++pending > 32 || (pendingBytes += event.data.byteLength) > 128 * 1024
      ) {
        rememberClose(
          !(event.data instanceof ArrayBuffer) || event.data.byteLength > 4096
            ? "control-frame-invalid"
            : "control-queue-limit",
        );
        safeClose(socket);
        return;
      }
      const bytes = new Uint8Array(event.data);
      let entry: ControlProgress | undefined;
      // Parse only the bounded control envelope; malformed input is still
      // rejected by the serialized handler, not by the diagnostic path.
      try {
        const envelope = new RoutedReader(bytes, "mlq1");
        const sequence = envelope.time();
        const opcode = envelope.fixed(1)[0];
        const payload = envelope.blob();
        let context: string | undefined;
        if (opcode === 3 && payload.length === 16) context = routedHex(payload);
        else if (opcode === 2) {
          context = this.#tickets.get(
            routedHex(new RoutedReader(payload, "map1").fixed(32)),
          )?.context.idHex;
        } else {
          const domains: Record<number, string> = {
            1: "mat1",
            4: "mrl1",
            5: "mas1",
            6: "mvp1",
          };
          const domain = domains[opcode];
          if (domain !== undefined) {
            context = routedHex(new RoutedReader(payload, domain).fixed(16));
          }
        }
        entry = progress.receive(sequence, opcode, context);
      } catch { /* Timing extraction carries no authority. */ }
      chain = chain.then(async () => {
        progress.start(entry);
        requireRouted(socket.readyState === WebSocket.OPEN && !this.#closed);
        if (link === undefined) {
          const r = new RoutedReader(bytes.slice(0, -64), "rpc1");
          requireRouted(r.text() === this.#options.deployment);
          const router = r.text();
          requireRouted(
            !this.#revoked.has(router) &&
              this.#options.routers.get(router)?.has(peer),
          );
          requireRouted(r.text() === this.#options.identity.did());
          const epoch = r.fixed(16);
          requireRouted(
            equalRoutedBytes(r.fixed(32), nonce) && this.#now() < issued + 60,
          );
          requireRouted(r.fixed(1)[0] === 1);
          r.end();
          await verifyRoutedRecord(bytes, router);
          requireRouted(
            socket.readyState === WebSocket.OPEN &&
              !this.#revoked.has(router) &&
              this.#options.routers.get(router)?.has(peer),
          );
          requireRouted(!this.#options.epochs.revoked(router));
          this.#options.epochs.consume(router, routedHex(epoch));
          const prior = this.#links.get(router);
          if (prior !== undefined) {
            this.#closeLink(prior, "control-link-replaced");
          }
          link = {
            router,
            epoch,
            epochHex: routedHex(epoch),
            peer,
            socket,
            contexts: new Map(),
            claims: new Map(),
            sequence: 0,
            progress,
            closed: false,
          };
          this.#links.set(router, link);
          clearTimeout(deadline);
          sendBounded(
            socket,
            new TextEncoder().encode("rpo1"),
            this.#limits.outputBytesPerSocket,
            rememberClose,
            "control",
          );
        } else {
          const r = new RoutedReader(bytes, "mlq1");
          const sequence = r.time();
          requireRouted(sequence === link.sequence + 1 && !link.closed);
          link.sequence = sequence;
          const op = r.fixed(1)[0];
          const payload = r.blob();
          r.end();
          let result: Uint8Array;
          let status = 0;
          try {
            result = await this.#control(link, op, payload);
          } catch {
            status = 1;
            result = new Uint8Array();
          }
          progress.handled(entry);
          requireRouted(!link.closed);
          progress.writing(entry);
          sendBounded(
            socket,
            new RoutedWriter("mls1").time(sequence).fixed(
              new Uint8Array([status]),
            ).blob(result).bytes,
            this.#limits.outputBytesPerSocket,
            rememberClose,
            "control",
            undefined,
            progress.completion(entry),
          );
        }
      }).catch(() => {
        progress.finish(entry, true);
        rememberClose("control-protocol");
        if (link !== undefined) this.#closeLink(link, closeReason!);
        else safeClose(socket);
      }).finally(() => {
        pending--;
        pendingBytes -= bytes.length;
      });
    });
  }

  async #control(
    link: Link,
    op: number,
    payload: Uint8Array,
  ): Promise<Uint8Array> {
    this.#pruneTickets();
    requireRouted(
      !link.closed && !this.#revoked.has(link.router) &&
        this.#options.routers.get(link.router)?.has(link.peer),
    );
    if (op === 3) {
      requireRouted(payload.length === 16);
      const context = link.contexts.get(routedHex(payload));
      if (context !== undefined) {
        this.#closeContext(link, context, "control-context-close");
      }
      return new Uint8Array();
    }
    if (op === 1) {
      const r = new RoutedReader(payload, "mat1");
      const id = r.fixed(16);
      const flags = r.blob();
      const parsed = parseRoutedJson(
        new TextDecoder("utf-8", { fatal: true }).decode(flags),
        ROUTED_DEFAULT_SLOT_LIMIT,
      );
      requireRouted(equalRoutedBytes(routedFlags(parsed), flags));
      const space = r.text();
      const epoch = r.time();
      r.end();
      requireRouted(
        isCanonicalEd25519DID(space) && epoch > 0 &&
          this.#options.ownership(space) === epoch,
      );
      let context = link.contexts.get(routedHex(id));
      if (context === undefined) {
        requireRouted(
          !exceedsLimit(link.contexts.size + 1, this.#limits.contextsPerLink),
        );
        context = {
          id,
          idHex: routedHex(id),
          flags,
          spaces: new Map(),
          usage: new Map(),
          totals: { ...NO_USAGE },
          grants: new Map(),
          released: new Set(),
          accepted: new Map(),
          tickets: new Set(),
          closed: false,
        };
        link.contexts.set(routedHex(id), context);
      }
      requireRouted(
        !context.closed && equalRoutedBytes(context.flags, flags) &&
          (context.spaces.has(space) ||
            !exceedsLimit(
              context.spaces.size + 1,
              this.#limits.spacesPerContext,
            )),
      );
      requireRouted(
        !context.spaces.has(space) || context.spaces.get(space) === epoch,
      );
      context.spaces.set(space, epoch);
      requireRouted(
        !exceedsLimit(this.#tickets.size + 1, this.#limits.tickets),
      );
      const ticketBytes = crypto.getRandomValues(new Uint8Array(32));
      const ticketId = routedHex(ticketBytes);
      this.#tickets.set(ticketId, {
        id: ticketId,
        context,
        link,
        expires: this.#now() + 15,
      });
      context.tickets.add(ticketId);
      return ticketBytes;
    }
    if (op === 6) {
      const r = new RoutedReader(payload, "mvp1");
      const id = r.fixed(16);
      const flags = r.blob();
      requireRouted(
        equalRoutedBytes(
          routedFlags(
            parseRoutedJson(
              new TextDecoder("utf-8", { fatal: true }).decode(flags),
              ROUTED_DEFAULT_SLOT_LIMIT,
            ),
          ),
          flags,
        ),
      );
      const proof = readRoutedProof(r.blob());
      r.end();
      let context = link.contexts.get(routedHex(id));
      if (context === undefined) {
        requireRouted(
          !exceedsLimit(link.contexts.size + 1, this.#limits.contextsPerLink),
        );
        context = {
          id,
          idHex: routedHex(id),
          flags,
          spaces: new Map(),
          usage: new Map(),
          totals: { ...NO_USAGE },
          grants: new Map(),
          released: new Set(),
          accepted: new Map(),
          tickets: new Set(),
          closed: false,
        };
        link.contexts.set(routedHex(id), context);
      }
      requireRouted(equalRoutedBytes(context.flags, flags));
      await this.#admitProof(link, context, proof);
      return new Uint8Array();
    }
    if (op === 2) {
      const r = new RoutedReader(payload, "map1");
      const ticket = this.#tickets.get(routedHex(r.fixed(32)));
      const proof = readRoutedProof(r.blob());
      r.end();
      // A redeemed ticket is no longer in `#tickets`, so it admits no proof.
      requireRouted(
        ticket !== undefined && ticket.link === link &&
          !ticket.context.closed && ticket.expires > this.#now(),
      );
      const context = ticket.context;
      await this.#admitProof(link, context, proof);
      return new Uint8Array();
    }
    const r = new RoutedReader(payload, op === 4 ? "mrl1" : "mas1");
    const context = link.contexts.get(routedHex(r.fixed(16)));
    requireRouted(context !== undefined && !context.closed);
    if (op === 4) {
      const principal = r.text();
      r.end();
      requireRouted(isCanonicalEd25519DID(principal));
      if (!context.grants.has(principal) || context.released.has(principal)) {
        return new Uint8Array();
      }
      for (const accepted of context.accepted.values()) {
        if (accepted.principal === principal) accepted.released = true;
      }
      context.released.add(principal);
      context.backend?.releasePrincipal(principal);
    } else {
      requireRouted(op === 5);
      const space = r.text();
      const epoch = r.time();
      r.end();
      requireRouted(
        isCanonicalEd25519DID(space) && epoch > 0 &&
          this.#options.ownership(space) === epoch &&
          (context.spaces.has(space) ||
            !exceedsLimit(
              context.spaces.size + 1,
              this.#limits.spacesPerContext,
            )),
      );
      requireRouted(
        !context.spaces.has(space) || context.spaces.get(space) === epoch,
      );
      context.spaces.set(space, epoch);
    }
    return new Uint8Array();
  }

  async #admitProof(
    link: Link,
    context: Context,
    proof: RoutedProof,
  ): Promise<void> {
    try {
      const statement = await verifyRoutedProof(proof, {
        router: link.router,
        deployment: this.#options.deployment,
        epoch: link.epoch,
        context: context.id,
        now: this.#now(),
      });
      requireRouted(
        !link.closed && !context.closed && statement.exp > this.#now() &&
          !this.#options.routers.has(statement.principal) &&
          this.#options.epochs.healthy,
      );
      const now = this.#now();
      const digest = routedHex(sha256(proof.statement));
      const key = `${statement.principal}:${routedHex(statement.challenge)}`;
      // A statement serves one live context; once that context closes,
      // another may present it until it expires.
      const owner = link.claims.get(key);
      requireRouted(owner === undefined || owner === context);
      const prior = context.accepted.get(key);
      requireRouted(
        prior === undefined || prior.digest === digest && !prior.released,
      );
      for (const [key, accepted] of context.accepted) {
        if (accepted.exp > now) continue;
        context.accepted.delete(key);
        link.claims.delete(key);
      }
      // A released principal whose statement has expired admits nothing
      // more, so the history forgets it, as the router's does; creating a
      // space releases its key once its genesis commits.
      for (const [principal, grant] of context.grants) {
        if (grant.statement.exp <= now && context.released.has(principal)) {
          context.grants.delete(principal);
          context.released.delete(principal);
        }
      }
      const held = (principal: string) =>
        (context.grants.get(principal)?.statement.exp ?? 0) > now &&
        !context.released.has(principal);
      if (
        prior === undefined &&
        exceedsLimit(context.accepted.size + 1, this.#limits.proofsPerContext)
      ) throw new RoutedProofRefusal("proof-limit");
      if (
        this.#limits.principalsPerContext !== null &&
        !held(statement.principal) &&
        exceedsLimit(
          [...context.grants.keys()].filter(held).length + 1,
          this.#limits.principalsPerContext,
        )
      ) throw new RoutedProofRefusal("principal-limit");
      if (
        !context.grants.has(statement.principal) &&
        exceedsLimit(
          context.grants.size + 1,
          this.#limits.principalHistoryPerContext,
        )
      ) throw new RoutedProofRefusal("principal-history-limit");
      context.accepted.set(key, {
        principal: statement.principal,
        digest,
        exp: statement.exp,
        released: false,
      });
      link.claims.set(key, context);
      context.grants.set(statement.principal, { statement, digest });
      this.#audit(link, context, "proof-accepted");
      context.released.delete(statement.principal);
      context.backend?.admitRoutedPrincipal(statement.principal, statement.exp);
    } catch (error) {
      this.#audit(
        link,
        context,
        "proof-denied",
        undefined,
        error instanceof RoutedProofRefusal ? error.reason : undefined,
      );
      this.#closeContext(link, context, "proof-denied");
      if (!this.#options.epochs.healthy) this.close();
      throw error;
    }
  }

  /**
   * Sets one session's usage in its context, or removes it when `usage` is
   * undefined, and moves every total it counts toward by the difference, so
   * a capacity check reads totals instead of summing sessions.
   */
  #setUsage(
    link: Link,
    context: Context,
    key: string,
    usage: Usage | undefined,
  ): void {
    if (this.#countedKinds.length === 0) return;
    const prior = context.usage.get(key);
    if (prior !== undefined) this.#count(link.router, context, prior, -1);
    if (usage === undefined) context.usage.delete(key);
    else {
      context.usage.set(key, usage);
      this.#count(link.router, context, usage, 1);
    }
  }

  #count(router: string, context: Context, usage: Usage, sign: 1 | -1) {
    const add = (totals: Totals) => {
      for (const kind of this.#countedKinds) {
        totals[kind] += sign *
          (kind === "sessions"
            ? 1
            : kind === "watches"
            ? usage.count
            : usage.holdings);
      }
    };
    add(context.totals);
    add(this.#toolshedTotals);
    for (
      const [totals, key] of [
        [this.#routerTotals, router],
        [this.#principalTotals, usage.principal],
      ] as const
    ) {
      let scope = totals.get(key);
      if (scope === undefined) totals.set(key, scope = { ...NO_USAGE });
      add(scope);
      if (this.#countedKinds.every((kind) => scope[kind] === 0)) {
        totals.delete(key);
      }
    }
  }

  #clearUsage(link: Link, context: Context): void {
    for (const key of [...context.usage.keys()]) {
      this.#setUsage(link, context, key, undefined);
    }
  }

  /**
   * The capacity limit that `principal`'s change to `context` passed, if
   * any: sessions, watches or holdings, per context, router link, toolshed
   * or principal. Only that principal's totals moved, so only its own are
   * read.
   */
  #overCapacity(
    link: Link,
    context: Context,
    principal: string,
  ): RefusalReason | undefined {
    if (this.#countedKinds.length === 0) return undefined;
    const l = this.#limits;
    const scopes: [Totals, "Context" | "Router" | "Toolshed" | "Principal"][] =
      [
        [context.totals, "Context"],
        [this.#routerTotals.get(link.router) ?? NO_USAGE, "Router"],
        [this.#toolshedTotals, "Toolshed"],
        [this.#principalTotals.get(principal) ?? NO_USAGE, "Principal"],
      ];
    for (
      const [kind, reason] of [
        ["sessions", "session-limit"],
        ["watches", "watch-limit"],
        ["holdings", "holdings-limit"],
      ] as const
    ) {
      for (const [totals, scope] of scopes) {
        if (exceedsLimit(totals[kind], l[`${kind}Per${scope}`])) return reason;
      }
    }
    return undefined;
  }

  #attachData(socket: WebSocket, peer: string): void {
    const countUsage = this.#countedKinds.length > 0;
    const countWatches = this.#countedKinds.includes("watches");
    const countHoldings = this.#countedKinds.includes("holdings");
    let ticket: Ticket | undefined;
    let backend: Backend | undefined;
    let compression = false;
    // Whether bodies sent on this socket are compressed: on once compression
    // is negotiated, and changed by a `memory.compression` control as the
    // direct server's is.
    let sendCompression = false;
    let negotiatedMemoryFlags: Record<string, unknown> | undefined;
    // The bounds on one message sent to the client, by whether it negotiated
    // `routedLargeMessagesV1`.
    let messageBounds = ROUTED_FRAME_BOUNDS;
    let failed = false;
    let closeReason: CloseReason | undefined;
    let outputLimit: OutputLimit | undefined;
    const rememberClose = (reason: CloseReason, output?: OutputLimit): void => {
      if (closeReason === undefined) {
        closeReason = reason;
        outputLimit = output;
      }
      if (
        ticket !== undefined && ticket.context.socket === socket &&
        ticket.context.closeReason === undefined
      ) {
        ticket.context.closeReason = closeReason;
        ticket.context.outputLimit = outputLimit;
      }
    };
    let pendingBytes = 0;
    let assemblingBytes = 0;
    // The request credit counts bodies as sent, and a compressed one may
    // expand 32 times. The bodies being decoded or waiting in the connection
    // for their turns are held expanded, so the chain charges each body's
    // expanded size before decoding it and keeps the total within
    // `limits.requestExpandedBytes`.
    let expandedBytes = 0;
    let expandedRoom: PromiseWithResolvers<boolean> | undefined;
    // A request body is decoded within the request bounds. Its declared
    // expansion is read within the largest any toolshed takes, so that one
    // past this toolshed's budget is refused as over the budget.
    const requestBounds = {
      raw: this.#limits.requestBytes,
      expanded: this.#limits.requestExpandedBytes,
    };
    const declaredBounds = {
      raw: this.#limits.requestBytes,
      expanded: MAX_DECOMPRESSED_MEMORY_MESSAGE_BYTES,
    };
    // Request credit granted to the router and not yet spent. The router
    // holds this less what the sender has not yet written.
    let credit = 0;
    let lastRequestOrdinal = 0;
    const pending = new Set<string>();
    const sessions = new Map<string, RoutedSession>();
    const opens = new Map<
      string,
      {
        space: string;
        principal: string;
        holdings?: number;
        reservation?: string;
        priorReservation?: {
          principal: string;
          count: number;
          holdings: number;
        };
      }
    >();
    const mutations =
      this.#trackWatchIds || this.#trackHoldings || this.#trackViews
        ? new Map<string, {
          key: string;
          session: RoutedSession;
          watches?: Set<string>;
          holdings?: number;
          views?: number;
          /** For a staged part, what the session stages once it is held. */
          staged?: RoutedStagedSet;
          /** The usage the session counted before the mutation. */
          prior?: { principal: string; count: number; holdings: number };
        }>()
        : undefined;
    const closes = new Map<string, string>();
    // By session, a promise that settles when the turn of the session's last
    // dispatched watch mutation, resumption or close ends; see `accountingKey`.
    const accounting = new Map<string, Promise<void>>();
    let chain = Promise.resolve();
    // Retained output pauses reads of new requests and their dispatch at the
    // high mark, half the socket's queued-output bound (half of
    // `ROUTED_RAW_LIMIT` when that bound is disabled), and releases both
    // below the low mark, a quarter of it. A slow but live reader is
    // back-pressured first; the bound's `queued-output` refusal is reached
    // only by a message that would take retained output past the bound
    // itself.
    const outputHighMark =
      (this.#limits.outputBytesPerSocket ?? ROUTED_RAW_LIMIT) / 2;
    const outputLowMark = outputHighMark / 2;
    let outputPaused = false;
    let outputResumed: PromiseWithResolvers<boolean> | undefined;

    const nonce = crypto.getRandomValues(new Uint8Array(32));
    const issued = this.#now();
    queueMicrotask(() => {
      void new RoutedWriter("rdh1").text(this.#options.identity.did()).fixed(
        nonce,
      ).time(issued)
        .sign(this.#options.identity).then((bytes) =>
          sendBounded(
            socket,
            bytes,
            this.#limits.outputBytesPerSocket,
            rememberClose,
            "data",
          )
        ).catch(() => safeClose(socket));
    });
    const deadline = setTimeout(() => safeClose(socket), 5000);

    /** Cancels socket-owned work even while the transport remains `CLOSING`. */
    const cancel = (): void => {
      if (failed) return;
      failed = true;
      clearTimeout(deadline);
      outputPaused = false;
      outputResumed?.resolve(false);
      outputResumed = undefined;
      expandedRoom?.resolve(false);
      expandedRoom = undefined;
      incoming.close();
      // Completed frames release their own reservations in the chain finalizer.
      // Only the incomplete body's reservation still belongs to the assembler.
      pendingBytes -= assemblingBytes;
      assemblingBytes = 0;
      outgoing.close();
    };

    const fail = (reason: CloseReason) => {
      rememberClose(reason);
      cancel();
      if (ticket !== undefined && ticket.context.socket === socket) {
        this.#closeContext(ticket.link, ticket.context, closeReason!);
      } else {
        backend?.close();
        safeClose(socket);
      }
    };
    // A header is admitted only within the request credit, which is granted
    // from the input budget and returned only as reservations are released,
    // so the body it reserves fits the budget.
    const incoming = new RouterAssembler((bytes) => {
      pendingBytes += bytes;
      assemblingBytes = bytes;
    });
    // Dispatch starts in socket order through `chain`, which checks and
    // reserves each request before handing its body to the Memory connection.
    // The connection orders turns per space itself (04-protocol.md section
    // 4.11.2), so the hand-off does not wait for a turn to end. The routes of
    // the requests whose turns are open attribute their responses; unsolicited
    // pushes carry their own routing fields.
    const dispatchRoutes = new Map<string, Record<string, unknown>>();
    // The turns handed to the connection and not yet ended, for `settled`.
    const openTurns = new Set<Promise<void>>();
    let enqueueSource: OutputSource | undefined;
    const outgoing = new RouterSender(
      (record, done) => socket.send(record, done),
      () => fail("socket-send-failure"),
      this.#limits.outputBytesPerSocket,
      {
        observe: (event) => {
          diagnostics.observe(
            event,
            event === "enqueue" ? enqueueSource : undefined,
          );
          if (event === "enqueue" || event === "complete") {
            updateOutputFlow();
            updateReadFlow();
          }
        },
      },
    );
    const diagnostics = new RoutedOutputDiagnostics(
      outgoing,
      () => socket.bufferedAmount,
    );
    let readsPaused = false;

    /**
     * Latches the watermark state from the sender's retained bytes. Output
     * admitted beyond the bounds holds the pause until it has been written.
     */
    const updateOutputFlow = (): void => {
      const bytes = outgoing.bufferedBytes;
      const beyond = outgoing.overflowBytes > 0;
      if (!outputPaused && (bytes >= outputHighMark || beyond)) {
        outputPaused = true;
      } else if (outputPaused && bytes < outputLowMark && !beyond) {
        outputPaused = false;
        outputResumed?.resolve(true);
        outputResumed = undefined;
      }
    };

    /** Holds the request chain while retained output is at the high mark. */
    const awaitOutputCapacity = async (): Promise<void> => {
      while (!failed && outputPaused) {
        outputResumed ??= Promise.withResolvers<boolean>();
        requireRouted(await outputResumed.promise);
      }
    };

    /** Holds the request chain until a body of `bytes` expanded fits the budget. */
    const awaitExpandedRoom = async (bytes: number): Promise<void> => {
      while (
        !failed && expandedBytes > 0 &&
        expandedBytes + bytes > this.#limits.requestExpandedBytes
      ) {
        expandedRoom ??= Promise.withResolvers<boolean>();
        requireRouted(await expandedRoom.promise);
      }
    };

    /** Returns request credit to the router. */
    const grantCredit = (bytes: number): void => {
      credit += bytes;
      outgoing.sendCredit(bytes);
    };

    /** Pauses at body boundaries while retained output holds request dispatch. */
    const updateReadFlow = (): void => {
      if (failed || socket.readyState !== WebSocket.OPEN) return;
      // Output at the high mark stops the next request until it falls below
      // the low mark. Finish an admitted input body before pausing, including
      // buffered records delivered by ws after pause. Its reservation still
      // obeys the hard cap.
      const pause = outputPaused && !incoming.receiving;
      if (pause === readsPaused) return;
      readsPaused = pause;
      if (pause) socket.pause();
      else socket.resume();
    };

    dataSocketLifecycles.set(socket, {
      cancel,
      get pendingBytes() {
        return pendingBytes;
      },
      get assemblingBytes() {
        return assemblingBytes;
      },
      get expandedBytes() {
        return expandedBytes;
      },
      get outputBytes() {
        return outgoing.bufferedBytes;
      },
      get outputPaused() {
        return outputPaused;
      },
      get settled() {
        // Every dispatch started and every open turn ended.
        return chain.then(() => Promise.all(openTurns)).then(
          () => undefined,
          () => undefined,
        );
      },
    });

    socket.addEventListener("close", () => {
      fail("data-peer-close");
      dataSocketLifecycles.delete(socket);
    }, { once: true });
    socket.addEventListener("error", () => {
      fail("data-socket-error");
    }, { once: true });
    // The parts of a split sync go out back to back, the server's in one
    // synchronous pass. They are bounded together, apart from other output:
    // the parts retained on the socket, of however many split syncs, by eight
    // times the queued-output bound (none when that bound is disabled), which
    // does not count them. Output without room under its bound waits beyond
    // it, in a room of one message's worth shared by parts and other output;
    // a reader that falls behind further is still closed.
    const partBound = this.#limits.outputBytesPerSocket === null
      ? null
      : 8 * this.#limits.outputBytesPerSocket;
    // The session whose split sync is being sent, empty when its first part
    // named none the host knows.
    let splitting: string | undefined;
    /** Whether `message` is a part of a split sync, the next of one if any. */
    const splitPart = (
      message: ServerMessage | MemoryCompressionControlMessage,
    ): boolean => {
      const sync = serverMessageSync(message);
      if (splitting !== undefined) {
        if (
          message.type !== "session/effect" || sync === undefined ||
          (splitting !== "" &&
            `${message.space} ${message.sessionId}` !== splitting)
        ) {
          fail("data-protocol");
          requireRouted(false);
        }
        if (sync.more !== true) splitting = undefined;
        return true;
      }
      if (sync?.more !== true) return false;
      splitting = "";
      if (message.type === "session/effect") {
        splitting = `${message.space} ${message.sessionId}`;
      } else if (message.type === "response") {
        const route = dispatchRoutes.get(message.requestId);
        const sessionId = isPlainObject(message.ok) &&
            typeof message.ok.sessionId === "string"
          ? message.ok.sessionId
          : route?.sessionId;
        if (typeof route?.space === "string" && typeof sessionId === "string") {
          splitting = `${route.space} ${sessionId}`;
        }
      }
      return true;
    };
    const send = (
      message: ServerMessage | MemoryCompressionControlMessage,
      encoded?: string,
    ): void => {
      if (
        failed || socket.readyState !== WebSocket.OPEN ||
        ticket?.context.closed ||
        ticket?.link.closed
      ) return;
      if (message.type === "hello.ok") {
        message.flags.connectionAuth = true;
        message.flags.routedAuthV1 = true;
        message.flags.routedCompressionV1 = true;
        sendBounded(
          socket,
          JSON.stringify({
            type: "router.ready",
            version: ROUTER_PROTOCOL_VERSION,
            memoryFlags: message.flags,
            routerEncodingNegotiation: true,
            routerRequestCredit: true,
            negotiatedMemoryFlags,
          }),
          this.#limits.outputBytesPerSocket,
          rememberClose,
          "data",
        );
        // The socket is ready: the router may now send requests within the
        // whole input budget, and gets each request's bytes back as its turn
        // ends.
        grantCredit(this.#limits.requestBytes);
        return;
      }
      const route = routerRoute(message);
      const source = outputSource(
        route,
        typeof route.requestId === "string"
          ? dispatchRoutes.get(route.requestId)
          : undefined,
      );
      if (message.type === "response") {
        pending.delete(message.requestId);
        const mutation = mutations?.get(message.requestId);
        mutations?.delete(message.requestId);
        if (mutation !== undefined) {
          if (!sessions.has(mutation.key)) {
            this.#setUsage(
              ticket!.link,
              ticket!.context,
              mutation.key,
              undefined,
            );
          } else if (message.error !== undefined) {
            // The server refused the mutation, which ends the set the session
            // was staging here, so no later part follows it. The server's
            // ends too, unless it refused a message it could not read or a
            // session whose lease ran out, and the answer does not say which:
            // the session counts what it counted before the mutation until
            // its next one is admitted. A refusal made here is settled where
            // it is made.
            mutation.session.staged = undefined;
            this.#setUsage(
              ticket!.link,
              ticket!.context,
              mutation.key,
              mutation.prior,
            );
          } else if (mutation.staged !== undefined) {
            // A staged part changes nothing the session holds yet.
            mutation.session.staged = mutation.staged;
          } else {
            mutation.session.staged = undefined;
            if (this.#trackWatchIds) {
              mutation.session.watches = mutation.watches;
            }
            if (this.#trackHoldings) {
              mutation.session.holdings = mutation.holdings;
            }
            if (this.#trackViews) mutation.session.views = mutation.views;
          }
        }
        const closed = closes.get(message.requestId);
        closes.delete(message.requestId);
        if (closed !== undefined && message.error === undefined) {
          sessions.delete(closed);
          this.#setUsage(ticket!.link, ticket!.context, closed, undefined);
        }
        const open = opens.get(message.requestId);
        if (open !== undefined) {
          this.#audit(
            ticket!.link,
            ticket!.context,
            message.error === undefined ? "session-admitted" : "session-denied",
            open.space,
          );
        }
        opens.delete(message.requestId);
        if (open?.reservation !== undefined) {
          this.#setUsage(
            ticket!.link,
            ticket!.context,
            open.reservation,
            message.error !== undefined && sessions.has(open.reservation)
              ? open.priorReservation
              : undefined,
          );
        }
        if (
          open !== undefined && isPlainObject(message.ok) &&
          typeof message.ok.sessionId === "string"
        ) {
          const key = `${open.space} ${message.ok.sessionId}`;
          const prior = sessions.get(key);
          sessions.set(key, {
            space: open.space,
            principal: open.principal,
            ...(this.#trackWatchIds
              ? { watches: prior?.watches ?? new Set<string>() }
              : {}),
            ...(this.#trackHoldings ? { holdings: open.holdings } : {}),
            ...(this.#trackViews ? { views: prior?.views ?? 0 } : {}),
          });
          if (countUsage) {
            this.#setUsage(ticket!.link, ticket!.context, key, {
              principal: open.principal,
              count: countWatches
                ? (prior?.watches?.size ?? 0) + (prior?.views ?? 0)
                : 0,
              holdings: countHoldings ? open.holdings ?? 0 : 0,
            });
          }
        }
      }
      if (message.type === "session/revoked") {
        const key = `${message.space} ${message.sessionId}`;
        sessions.delete(key);
        this.#setUsage(ticket!.link, ticket!.context, key, undefined);
      }
      const payload = encoded ?? encodeMemoryBoundary(message);
      const bytes = new TextEncoder().encode(payload);
      // A client that negotiated `messageCompressionV1` and
      // `routedCompressionV1` receives each message of 1 KiB or more that gzip
      // makes smaller as the routed compression envelope, which the router
      // forwards as an opaque binary body. The output bounds apply to what goes
      // on the socket.
      const frame = sendCompression
        ? compressRoutedPayload(
          payload,
          bytes,
          "space" in message && typeof message.space === "string"
            ? message.space
            : undefined,
          messageBounds.expanded,
          nativeGzip,
        )
        : payload;
      const size = typeof frame === "string" ? bytes.length : frame.length;
      const part = splitPart(message);
      // A message without room under its bound waits beyond it, behind the
      // output already retained, rather than closing the socket.
      const beyond = checkOutput(
        socket,
        size,
        part
          ? outgoing.partBytes
          : Math.max(socket.bufferedAmount, outgoing.boundedBytes),
        part ? partBound : this.#limits.outputBytesPerSocket,
        rememberClose,
        "data",
        message.type,
        () => ({
          ...diagnostics.snapshot(source),
          messageSizes: outputSizeBreakdown(
            message,
            bytes.length,
            this.#limits.frameSlots,
          ),
        }),
        part ? "sync-parts" : "queued-output",
        messageBounds.raw,
        outgoing.overflowBytes,
      );
      enqueueSource = source;
      try {
        outgoing.send(
          route,
          frame,
          beyond ? "overflow" : part ? "part" : "queued",
        );
      } finally {
        enqueueSource = undefined;
      }
    };
    socket.addEventListener("message", (event: { data: unknown }) => {
      if (failed || socket.readyState !== WebSocket.OPEN) return;
      let frame: string | Uint8Array | undefined =
        typeof event.data === "string"
          ? event.data
          : event.data instanceof ArrayBuffer
          ? new Uint8Array(event.data)
          : undefined;
      let route: Record<string, unknown> | undefined;
      let reservedBytes: number | undefined;
      if (ticket !== undefined) {
        try {
          requireRouted(frame instanceof Uint8Array);
          if (decodeRouterRecord(frame).kind === 0) {
            requireRouted(!incoming.receiving);
            const header = decodeRouterHeader(frame);
            requireRouted(
              header.requestOrdinal !== undefined &&
                lastRequestOrdinal < ROUTER_MAX_REQUEST_ORDINAL &&
                header.requestOrdinal === lastRequestOrdinal + 1,
            );
            if (header.bytes > this.#limits.requestBytes) {
              fail("data-queue-limit");
              return;
            }
            // The router sends a header only within the credit it has
            // received. One past it comes from a broken router; accepting it
            // would return more credit than the window when its turn ends.
            if (header.bytes > credit - outgoing.unsentCredit) {
              fail("data-queue-limit");
              return;
            }
            credit -= header.bytes;
            lastRequestOrdinal = header.requestOrdinal;
            incoming.receive(frame);
            updateReadFlow();
            return;
          }
          requireRouted(incoming.receiving);
          const complete = incoming.receive(frame);
          if (complete !== undefined) assemblingBytes = 0;
          updateReadFlow();
          if (complete === undefined) return;
          frame = complete.payload;
          route = complete.header.route;
          reservedBytes = complete.header.bytes;
        } catch {
          fail("data-protocol");
          return;
        }
      }
      // A streamed request's reservation was checked against the credit; a
      // whole frame, only the router's hello, keeps the default bound.
      if (
        frame === undefined ||
        (route === undefined
          ? (pendingBytes += typeof frame === "string"
            ? new TextEncoder().encode(frame).length
            : frame.length) > ROUTED_QUEUE_LIMIT
          : pendingBytes > this.#limits.requestBytes)
      ) {
        fail(frame === undefined ? "data-protocol" : "data-queue-limit");
        return;
      }
      const frameBytes = reservedBytes ??
        (typeof frame === "string"
          ? new TextEncoder().encode(frame).length
          : frame.length);
      // The request this frame carries, once its identifier is checked, and
      // its route as dispatched, so the release removes only its own: the
      // router lets a client reuse an answered ID while this turn is open.
      let dispatchedRequest: string | undefined;
      let dispatchedRoute: Record<string, unknown> | undefined;
      // Whether the body reached the connection: its turn then owns the
      // frame's reservation and releases it when the turn ends.
      let handedOver = false;
      // The expanded size this body has charged, once the chain reaches it.
      let expanded = 0;
      // Lets the session's next watch mutation or resumption be dispatched.
      let settleAccounting: (() => void) | undefined;
      const release = (): void => {
        settleAccounting?.();
        if (
          dispatchedRequest !== undefined &&
          dispatchRoutes.get(dispatchedRequest) === dispatchedRoute
        ) dispatchRoutes.delete(dispatchedRequest);
        pendingBytes -= frameBytes;
        if (expanded > 0) {
          expandedBytes -= expanded;
          expandedRoom?.resolve(true);
          expandedRoom = undefined;
        }
        // A request's turn has ended: its declared bytes go back to the router
        // as credit for the next requests.
        if (reservedBytes !== undefined && !failed) grantCredit(reservedBytes);
        updateReadFlow();
      };
      chain = chain.then(async () => {
        if (failed) return;
        if (ticket !== undefined) {
          const size = typeof frame === "string"
            ? frameBytes
            : routedDeclaredExpansion(frame, compression, declaredBounds);
          // A body that alone expands past the budget is refused, as one
          // sent past it is: a routed request is at most
          // `limits.requestExpandedBytes` expanded.
          const budget = this.#limits.requestExpandedBytes;
          if (size > budget) return fail("data-queue-limit");
          if (expandedBytes > 0 && expandedBytes + size > budget) {
            await awaitExpandedRoom(size);
          }
          expanded = size;
          expandedBytes += size;
        }
        // Only the active chain entry waits. Queued frames retain their input
        // reservation, and unsolicited pushes retain hard output admission.
        if (outputPaused) await awaitOutputCapacity();
        requireRouted(
          !failed && socket.readyState === WebSocket.OPEN && !this.#closed,
        );
        const parsed = ticket === undefined
          ? {
            body: routedObject(
              // Two independently bounded 2 KiB descriptors plus hello fields.
              parseRoutedJson(
                typeof frame === "string" ? frame : "",
                2 * 2048 + 16,
              ),
            ),
            payload: "",
            space: undefined,
          }
          : await decodeRoutedFrameAsync(
            frame,
            compression,
            this.#limits.frameSlots,
            this.#limits.holdingsPerSession,
            requestBounds,
          );
        const body = parsed.body;
        if (ticket === undefined) {
          requireRouted(
            typeof frame === "string" && body.type === "router.hello" &&
              body.version === ROUTER_PROTOCOL_VERSION &&
              body.routerRequestCredit === true &&
              Object.keys(body).every((key) =>
                [
                  "type",
                  "version",
                  "memoryFlags",
                  "negotiatedMemoryFlags",
                  "routerRequestCredit",
                  "routerTicket",
                  "routerBinding",
                ]
                  .includes(key)
              ),
          );
          const id = routedHex(readRoutedHex(body.routerTicket, 32));
          const selected = this.#tickets.get(id);
          // Check the live ticket before signature verification, then recheck
          // after its await and atomically consume it against this socket nonce.
          requireRouted(
            selected !== undefined &&
              selected.expires > this.#now() && !selected.link.closed &&
              !selected.context.closed && selected.link.peer === peer,
          );
          requireRouted(
            equalRoutedBytes(
              routedFlags(body.memoryFlags),
              selected.context.flags,
            ),
          );
          const supported = () => ({
            ...this.#options.server.memoryProtocolFlags(),
            connectionAuth: true,
            routedAuthV1: true,
            routedCompressionV1: true,
          });
          const encodingBytes = validatedRoutedEncodingFlags(
            body.negotiatedMemoryFlags,
            body.memoryFlags,
            supported(),
            ["routerEncodingNegotiation", "routerRequestCredit"],
          );
          const binding = new RoutedReader(
            await verifyRoutedRecord(
              readRoutedBase64(body.routerBinding),
              selected.link.router,
            ),
            "rdb1",
          );
          requireRouted(
            binding.text() === selected.link.router &&
              binding.text() === this.#options.deployment &&
              binding.text() === this.#options.identity.did(),
          );
          requireRouted(
            equalRoutedBytes(binding.fixed(16), selected.link.epoch) &&
              equalRoutedBytes(binding.fixed(16), selected.context.id),
          );
          requireRouted(
            routedHex(binding.fixed(32)) === selected.id &&
              equalRoutedBytes(binding.fixed(32), nonce) &&
              binding.time() === issued,
          );
          requireRouted(
            equalRoutedBytes(binding.fixed(32), sha256(selected.context.flags)),
          );
          requireRouted(
            equalRoutedBytes(binding.fixed(32), sha256(encodingBytes)),
          );
          binding.end();
          // Signature verification yields. Recheck the exact live ticket and
          // atomically consume it only after binding it to this socket's nonce.
          // Another socket may have redeemed it meanwhile, which removed it.
          requireRouted(
            !failed && socket.readyState === WebSocket.OPEN &&
              this.#tickets.get(id) === selected &&
              selected.expires > this.#now() &&
              this.#now() < issued + 15 && !selected.link.closed &&
              !selected.context.closed &&
              !this.#revoked.has(selected.link.router),
          );
          // Endpoint capabilities can change while signature verification yields.
          validatedRoutedEncodingFlags(
            body.negotiatedMemoryFlags,
            body.memoryFlags,
            supported(),
            ["routerEncodingNegotiation", "routerRequestCredit"],
          );
          negotiatedMemoryFlags = routedObject(body.negotiatedMemoryFlags);
          // The negotiated flags, not the client's own: they hold only what
          // every toolshed behind the router advertises, so the client was
          // told it too.
          messageBounds = negotiatedMemoryFlags.routedLargeMessagesV1 === true
            ? ROUTED_LARGE_FRAME_BOUNDS
            : ROUTED_FRAME_BOUNDS;
          // A redeemed ticket is dropped here: a context redeems one for
          // every data socket it opens, so tickets kept longer would count
          // against `limits.tickets`.
          this.#tickets.delete(id);
          selected.context.tickets.delete(id);
          ticket = selected;
          clearTimeout(deadline);
          const context = selected.context;
          const prior = context.socket;
          context.backend?.close();
          this.#clearUsage(selected.link, context);
          context.socket = socket;
          // The replacement socket has its own failure history.
          context.closeReason = undefined;
          context.outputLimit = undefined;
          context.sessions = sessions;
          backend = this.#options.server.connectRouted(
            send,
            (space) =>
              !context.closed && !selected.link.closed &&
              context.spaces.has(space) &&
              context.spaces.get(space) === this.#options.ownership(space),
            // A sync that one message could not carry, past the frame cap or
            // the bytes a message may take, is split for a client that takes
            // one in parts. A compressed message may take what its receiver
            // expands it to, as text what goes on the socket; read at each
            // send, since a client can turn compression off.
            {
              bytes: ROUTED_PART_BYTES,
              values: this.#limits.frameSlots,
              get whole() {
                return sendCompression
                  ? messageBounds.expanded
                  : messageBounds.raw;
              },
            },
          );
          context.backend = backend;
          if (prior !== undefined && prior !== socket) {
            safeClose(prior);
          }
          for (const [principal, grant] of context.grants) {
            if (grant.statement.exp > this.#now()) {
              backend.admitRoutedPrincipal(principal, grant.statement.exp);
              if (context.released.has(principal)) {
                backend.releasePrincipal(principal);
              }
            }
          }
          // Bodies are compressed end to end only for a client that offered
          // `routedCompressionV1`: an older SDK takes binary frames on a
          // credited connection for router credit.
          compression = negotiatedMemoryFlags.messageCompressionV1 === true &&
            negotiatedMemoryFlags.routedCompressionV1 === true;
          sendCompression = compression;
          const hello = {
            type: "hello",
            protocol: "memory",
            flags: negotiatedMemoryFlags,
          };
          try {
            await backend.receive(`fvj1:${JSON.stringify(hello)}`);
          } catch (error) {
            rememberClose("backend-failure");
            throw error;
          }
          return;
        }
        requireRouted(
          !failed && socket.readyState === WebSocket.OPEN &&
            backend !== undefined && ticket.context.socket === socket &&
            !ticket.link.closed && !ticket.context.closed,
        );
        requireRouted(
          JSON.stringify(routerRoute(body)) ===
            JSON.stringify(routerRoute(route)),
        );
        requireRouted(
          ![
            "routerTicket",
            "routerBinding",
            "forwarded",
            "contextId",
            "upstream",
            "host",
            "authorization",
            "invocation",
            "actingAs",
            "statement",
          ].some((key) =>
            body[key] !== undefined &&
            // A client's proof chain is the one `authorization` a router
            // forwards (04-protocol.md §4.5.1); the server verifies it.
            !(key === "authorization" && carriesOnlySessionOpenProofs(body))
          ),
        );
        if (body.type === "memory.compression") {
          // The router answers this control itself, for every toolshed on the
          // connection; a router that forwards it changes this socket's send
          // mode, and the reply states the mode now in force.
          requireRouted(typeof body.enabled === "boolean");
          routedIdentifier(body.requestId);
          sendCompression = compression && body.enabled;
          send({
            type: "memory.compression",
            requestId: body.requestId,
            enabled: sendCompression,
          });
          return;
        }
        requireRouted(
          parsed.space !== undefined &&
            ticket.context.spaces.has(parsed.space) &&
            ticket.context.spaces.get(parsed.space) ===
              this.#options.ownership(parsed.space),
        );
        routedIdentifier(body.requestId);
        if (
          pending.has(body.requestId) ||
          exceedsLimit(pending.size + 1, this.#limits.requestsPerContext)
        ) {
          rememberClose(
            pending.has(body.requestId) ? "duplicate-request" : "request-cap",
          );
          requireRouted(false);
        }
        pending.add(body.requestId);
        dispatchedRoute = routerRoute(body);
        dispatchRoutes.set(body.requestId, dispatchedRoute);
        const requestId = body.requestId;
        dispatchedRequest = requestId;
        const redeemed = ticket;
        // Denies this request alone, answered rather than closing the socket:
        // the socket and its other sessions go on, and the answer undoes any
        // reservation. It is called where the request is judged, after the
        // last wait, so the output still has room for the answer.
        const refuse = (reason: RefusalReason): void => {
          // A watch mutation refused here never reached the server, which
          // still holds any set the session was staging: the session keeps
          // it, and the usage it counted before the request, unless the
          // session has gone or the context has moved to another socket.
          const mutation = mutations?.get(requestId);
          if (mutation !== undefined) {
            mutations!.delete(requestId);
            if (redeemed.context.socket === socket) {
              this.#setUsage(
                redeemed.link,
                redeemed.context,
                mutation.key,
                sessions.has(mutation.key) ? mutation.prior : undefined,
              );
            }
          }
          this.#audit(
            redeemed.link,
            redeemed.context,
            "request-refused",
            undefined,
            reason,
          );
          try {
            send({
              type: "response",
              requestId,
              error: {
                name: "AuthorizationError",
                message: "Routed memory request denied",
                ...(RETRIABLE_REFUSALS.has(reason) ? { retriable: true } : {}),
              },
            } as ServerMessage);
          } catch {
            fail("socket-send-failure");
          }
        };
        // While quota mirrors are kept, a session's watch mutations,
        // resumptions and close are dispatched one at a time, each once the
        // turn of the one before it has ended: each reads or changes the
        // session's mirrors, which change only when that one is answered. The
        // router holds a session's requests behind its unanswered watch
        // mutation, but holds neither a resumption behind a watch mutation nor
        // the reverse, so this waits rarely. While it waits, this socket's
        // later requests wait with it, in order. Only the chain's head waits,
        // so one request at most is waiting for a key.
        const key = mutations === undefined
          ? undefined
          : accountingKey(body, parsed.space);
        if (key !== undefined) {
          while (accounting.has(key)) {
            await accounting.get(key);
            requireRouted(
              !failed && socket.readyState === WebSocket.OPEN &&
                !ticket.link.closed && !ticket.context.closed,
            );
          }
          const settled = Promise.withResolvers<void>();
          accounting.set(key, settled.promise);
          settleAccounting = () => {
            if (accounting.get(key) === settled.promise) accounting.delete(key);
            settled.resolve();
          };
        }
        // Output may have filled since the chain's head checked it, with the
        // answer to an earlier request while this one decoded or waited for
        // its session's turn. The wait comes before the checks below, so
        // nothing changes between a check and the hand-off it admits.
        if (outputPaused) await awaitOutputCapacity();
        requireRouted(
          !failed && socket.readyState === WebSocket.OPEN &&
            !ticket.link.closed && !ticket.context.closed,
        );
        if (body.type === "session.open") {
          requireRouted(typeof body.principal === "string");
          // The router forwards an open only for a principal it holds, so
          // one this context no longer holds crossed a release or an expiry
          // on the way. An expired grant passes once the router has the
          // client sign again; a released or unknown principal does not.
          const grant = ticket.context.grants.get(body.principal);
          if (
            grant === undefined || ticket.context.released.has(body.principal)
          ) return refuse("principal-not-held");
          if (grant.statement.exp <= this.#now()) {
            return refuse("principal-expired");
          }
          const session = routedObject(body.session);
          requireRouted(session.actingAs === undefined);
          if (
            exceedsLimit(
              sessions.size + opens.size + 1,
              this.#limits.sessionsPerContext,
            )
          ) {
            return refuse("session-limit");
          }
          const priorKey = typeof session.sessionId === "string"
            ? `${parsed.space} ${session.sessionId}`
            : undefined;
          const prior = priorKey === undefined
            ? undefined
            : sessions.get(priorKey);
          requireRouted(
            prior === undefined || prior.principal === body.principal,
          );
          const holdings = body.holdings === undefined
            ? prior?.holdings ?? 0
            : routedListLength(body.holdings);
          const reservation = countUsage
            ? prior === undefined ? `pending ${body.requestId}` : priorKey!
            : undefined;
          // Registered first, so a refusal's answer undoes the reservation.
          opens.set(body.requestId, {
            space: parsed.space,
            principal: body.principal,
            ...(this.#trackHoldings ? { holdings } : {}),
            ...(reservation === undefined ? {} : {
              reservation,
              priorReservation: ticket.context.usage.get(reservation),
            }),
          });
          if (reservation !== undefined) {
            // Until a resumption is answered the server keeps what the session
            // holds, the parts of a set it was staging included, so it counts
            // the larger of that and what the open declares.
            const before = ticket.context.usage.get(reservation);
            this.#setUsage(ticket.link, ticket.context, reservation, {
              principal: body.principal,
              count: countWatches
                ? Math.max(
                  before?.count ?? 0,
                  (prior?.watches?.size ?? 0) + (prior?.views ?? 0),
                )
                : 0,
              holdings: countHoldings
                ? Math.max(before?.holdings ?? 0, holdings)
                : 0,
            });
          }
          const over = this.#overCapacity(
            ticket.link,
            ticket.context,
            body.principal,
          );
          if (over !== undefined) return refuse(over);
        } else {
          routedIdentifier(body.sessionId);
          const session = sessions.get(`${parsed.space} ${body.sessionId}`);
          // A session revoked after the router forwarded this request, as
          // the creating session is once its genesis ACL commits: the
          // revocation notice is already on its way to the router, which
          // then denies the session's requests itself, so this one is
          // denied as the router would deny it.
          if (session === undefined) {
            return refuse("session-not-held");
          }
          requireRouted(session.space === parsed.space);
          if (
            body.type === "session.watch.set" ||
            body.type === "session.watch.add" ||
            body.type === "session.watch.remove"
          ) {
            const listed = body.type === "session.watch.remove"
              ? body.watchIds
              : body.watches;
            requireRouted(Array.isArray(listed));
            // A set staged in parts (`body.stage`, `body.part`) is checked as
            // the set its parts so far make, starting from the parts held when
            // this one follows them; the server refuses one that does not. A
            // part that says more follow is held and changes nothing the
            // session holds, though its set counts from its first part
            // (below). The parts are seen in order, each after the one before
            // it was answered: the router holds a session's requests behind
            // its unanswered watch mutation, and this host dispatches a
            // session's watch mutations one at a time. A refusal made here
            // leaves `session.staged` and its count, as the server still holds
            // the set; the server's refusal ends `session.staged` and leaves
            // the count, as a server that refused a message it could not read,
            // or a session whose lease ran out, still holds the set's parts.
            const set = body.type === "session.watch.set";
            // As the Memory server reads them from a set alone.
            requireRouted(
              !set ||
                (body.part === undefined) === (body.stage === undefined) &&
                  (body.part === undefined ||
                    (Number.isSafeInteger(body.part) &&
                      (body.part as number) >= 0 &&
                      isRoutedIdentifier(body.stage))) &&
                  (body.more === undefined ||
                    (body.more === true && body.part !== undefined)),
            );
            const staging = set && body.more === true;
            const base = set && typeof body.part === "number" &&
                body.part > 0 && session.staged?.stage === body.stage &&
                session.staged?.parts === body.part
              ? session.staged
              : undefined;
            // Mirrored only while a watch quota needs the IDs; see
            // `#trackWatchIds`.
            const watches = this.#trackWatchIds
              ? set ? new Set<string>(base?.watches) : new Set(session.watches)
              : undefined;
            for (const watch of listed) {
              const id = body.type === "session.watch.remove"
                ? watch
                : routedObject(watch).id;
              routedIdentifier(id);
              if (body.type === "session.watch.remove") watches?.delete(id);
              else watches?.add(id);
            }
            const key = `${parsed.space} ${body.sessionId}`;
            // Only a `session.watch.set` replaces a session's holdings and
            // views. The Memory server reads `watches` alone from an add,
            // and `watchIds` alone from a removal, so holdings or views named
            // on either change nothing the session holds, and counting them
            // would put the session's usage below what the server keeps for
            // it. On every request they must still be lists.
            const named = (
              field: unknown,
              held: number,
              staged: number | undefined,
            ): number => {
              const length = field === undefined
                ? undefined
                : routedListLength(field);
              if (!set || (length === undefined && staged === undefined)) {
                return held;
              }
              return (staged ?? 0) + (length ?? 0);
            };
            const holdings = named(
              body.holdings,
              session.holdings ?? 0,
              base?.holdings,
            );
            const views = named(body.views, session.views ?? 0, base?.views);
            // A well-formed later part that does not follow the parts held is
            // refused for good. Checked as a set of its own, it could follow
            // parts the server still holds after a refusal that ended the set
            // here, and apply them uncounted.
            if (
              mutations !== undefined && set && base === undefined &&
              typeof body.part === "number" && body.part > 0
            ) {
              return refuse("staged-set-not-held");
            }
            // Bounds on what one session holds, refused for good: the watch
            // IDs by `limits.watchesPerSession`, the views by
            // `limits.viewsPerSession`.
            // The request is well formed, and for a `session.watch.add`
            // whether it fits depends on the IDs the session already holds,
            // so it is answered and the socket stays open, as the router
            // answers it; a `session.watch.set` that names more IDs than a
            // session may hold is answered the same way. A set staged in parts
            // names its holdings over several frames, which the frame bound on
            // holdings does not bound, so its holdings are bounded here too.
            if (
              exceedsLimit(
                watches?.size ?? 0,
                this.#limits.watchesPerSession,
              ) ||
              exceedsLimit(views, this.#limits.viewsPerSession) ||
              (body.part !== undefined &&
                exceedsLimit(holdings, this.#limits.holdingsPerSession))
            ) {
              return refuse("frame-limit");
            }
            const held = {
              count: countWatches
                ? (session.watches?.size ?? 0) + (session.views ?? 0)
                : 0,
              holdings: countHoldings ? session.holdings ?? 0 : 0,
            };
            // Registered first, so a refusal here, or the server's answer
            // refusing the mutation, undoes the reservation.
            mutations?.set(body.requestId, {
              key,
              session,
              ...(this.#trackWatchIds ? { watches } : {}),
              ...(this.#trackHoldings ? { holdings } : {}),
              ...(this.#trackViews ? { views } : {}),
              ...(staging
                ? {
                  staged: {
                    stage: body.stage as string,
                    parts: (body.part as number) + 1,
                    ...(watches === undefined ? {} : { watches }),
                    ...(body.holdings === undefined &&
                        base?.holdings === undefined
                      ? {}
                      : { holdings }),
                    ...(body.views === undefined && base?.views === undefined
                      ? {}
                      : { views }),
                  },
                }
                : {}),
              prior: ticket.context.usage.get(key),
            });
            // A session staging a set counts the larger of what it holds and
            // what the set's parts so far make, from the first part until the
            // set is applied or ends: the server holds the parts meanwhile,
            // and the set replaces what the session holds at its last part.
            if (countWatches || countHoldings) {
              const count = (watches?.size ?? 0) + views;
              this.#setUsage(ticket.link, ticket.context, key, {
                principal: session.principal,
                count: !countWatches
                  ? 0
                  : staging
                  ? Math.max(held.count, count)
                  : count,
                holdings: !countHoldings
                  ? 0
                  : staging
                  ? Math.max(held.holdings, holdings)
                  : holdings,
              });
            }
            const over = this.#overCapacity(
              ticket.link,
              ticket.context,
              session.principal,
            );
            if (over !== undefined) return refuse(over);
          }
        }
        // Retain the frame's queue budget until its protected Memory turn ends.
        // Control-link revocation can still close/fence that turn independently.
        if (
          body.type === "session.close" && typeof body.sessionId === "string"
        ) {
          const key = `${parsed.space} ${body.sessionId}`;
          closes.set(body.requestId, key);
        }
        // Hand the body over without waiting for its turn to end. The frames
        // that queue in the connection let the server's subscription refresh
        // wait until no frame is pending and evaluate one pass for many
        // commits (04-protocol.md section 4.11.2); a hand-off that waited kept
        // that queue empty, so every commit ran its own refresh pass and the
        // socket carried one request at a time. The reservation, the route and
        // the request credit the router gets back wait for the turn.
        handedOver = true;
        const turn: Promise<void> = backend.receive(parsed.payload).catch(
          () => {
            if (failed) return;
            rememberClose("backend-failure");
            fail("data-protocol");
          },
        ).finally(() => {
          openTurns.delete(turn);
          release();
        });
        openTurns.add(turn);
      }).catch(() => {
        if (!failed) fail("data-protocol");
      }).finally(() => {
        if (!handedOver) release();
      });
    });
  }
}

/**
 * The session whose quota mirrors `body` reads or changes: a watch
 * mutation's or a close's, or the one a `session.open` resumes. Undefined for
 * any other request, and for an open that starts a new session.
 */
function accountingKey(
  body: Record<string, unknown>,
  space: string,
): string | undefined {
  if (
    body.type === "session.watch.set" || body.type === "session.watch.add" ||
    body.type === "session.watch.remove" || body.type === "session.close"
  ) {
    return typeof body.sessionId === "string"
      ? `${space} ${body.sessionId}`
      : undefined;
  }
  if (body.type !== "session.open" || !isPlainObject(body.session)) {
    return undefined;
  }
  return typeof body.session.sessionId === "string"
    ? `${space} ${body.session.sessionId}`
    : undefined;
}

/**
 * The number of entries in a request's `holdings` or `views`, which must be
 * a JSON list, as the SDK sends and the router requires; anything else is
 * malformed. A record cannot be counted by its members instead: the frame
 * parser admits one under `holdings`, and the Memory server decodes a
 * record tagged `/quote` into the list it wraps, of any length.
 */
function routedListLength(list: unknown): number {
  requireRouted(Array.isArray(list));
  return list.length;
}

/**
 * Validates effective encoding capabilities against the original client and
 * current endpoint, returning canonical bytes for their separate signed hash.
 * The router authenticates the public snapshot; this check enforces its local
 * bounds. Private capability names and `serverExecution` must be absent.
 *
 * @throws If a descriptor is malformed, exceeds its bounds, changes the wire
 * mode, omits routed authentication, or enables an unsupported capability.
 */
export function validatedRoutedEncodingFlags(
  effective: unknown,
  original: unknown,
  supported: unknown,
  privateCapabilities: readonly string[],
): Uint8Array {
  const bytes = routedFlags(effective);
  // The backend must accept known capability types before the live connection
  // is replaced. Parsing is validation only: the signed descriptor keeps its
  // unknown fields, omissions, and array order.
  requireRouted(parseMemoryProtocolFlags(effective) !== null);
  routedFlags(original);
  routedFlags(supported);
  const selected = routedObject(effective);
  const client = routedObject(original);
  const endpoint = routedObject(supported);
  requireRouted(
    (client.modernCellRep === undefined ||
      typeof client.modernCellRep === "boolean") &&
      (endpoint.modernCellRep === undefined ||
        typeof endpoint.modernCellRep === "boolean") &&
      (selected.modernCellRep === true) === (client.modernCellRep === true) &&
      (selected.modernCellRep === true) === (endpoint.modernCellRep === true) &&
      !Object.hasOwn(selected, "serverExecution") &&
      privateCapabilities.every((key) => !Object.hasOwn(selected, key)),
  );
  for (const [key, value] of Object.entries(selected)) {
    // A false boolean or empty set enables nothing, even when an older peer
    // has no entry or a different value kind for the capability.
    for (const descriptor of [client, endpoint]) {
      const available = Object.hasOwn(descriptor, key)
        ? descriptor[key]
        : undefined;
      if (Array.isArray(value)) {
        requireRouted(
          value.length === 0 ||
            Array.isArray(available) &&
              value.every((member) => available.includes(member)),
        );
      } else {
        requireRouted(
          value === false || available === true,
        );
      }
    }
  }
  return bytes;
}

/** Starts closure and permits a paused socket to receive the peer's reply. */
export function safeClose(socket: WebSocket): void {
  dataSocketLifecycles.get(socket)?.cancel();
  controlSocketDiagnostics.get(socket)?.close();
  try {
    if (
      socket.readyState === WebSocket.OPEN ||
      socket.readyState === WebSocket.CONNECTING
    ) {
      socket.close(1008, "Routed memory connection ended");
    }
    // A paused reader must receive the peer's closing handshake. Request
    // dispatch is fenced by the socket's `CLOSING` state.
    if (socket.readyState === WebSocket.CLOSING && socket.isPaused) {
      socket.resume();
    }
  } catch { /* A concurrent transport close already ended the socket. */ }
}

/** Marks output failures before closing, so close callbacks retain the cause. */
export function sendBounded(
  socket: WebSocket,
  bytes: string | Uint8Array,
  queueLimit: number | null,
  rememberClose: (reason: CloseReason, output?: OutputLimit) => void,
  endpoint: OutputLimit["endpoint"],
  messageType?: OutputLimit["messageType"],
  /** Optional diagnostic observer; response dispatch remains synchronous. */
  completed?: (error?: Error | null) => void,
): void {
  const size = typeof bytes === "string"
    ? new TextEncoder().encode(bytes).length
    : bytes.length;
  checkOutput(
    socket,
    size,
    socket.bufferedAmount,
    queueLimit,
    rememberClose,
    endpoint,
    messageType,
  );
  try {
    socket.send(bytes instanceof Uint8Array ? bytes.slice() : bytes, completed);
  } catch (error) {
    rememberClose("socket-send-failure");
    throw error;
  }
}

/**
 * Checks output and records operands before terminating a full socket, and
 * returns whether the message goes beyond `queueLimit`. A message larger than
 * `messageLimit` is refused on any socket: the most its receiver takes,
 * `ROUTED_RAW_LIMIT` unless a data socket's client negotiated
 * `routedLargeMessagesV1`. Otherwise `queueLimit`, when enabled, bounds the
 * queued bytes plus the message. A message without room under it goes beyond
 * it: on a control socket only when the socket holds nothing, and on a data
 * socket, which gives the `overflowBytes` it retains beyond its bounds, while
 * those, any unflushed socket bytes past the bound and the message together
 * take at most `messageLimit`, the room for one message its client takes.
 * Past that room it is refused as `queued`. A part of a split sync is checked
 * against the parts retained and their own bound.
 */
function checkOutput(
  socket: WebSocket,
  size: number,
  bufferedBytes: number,
  queueLimit: number | null,
  rememberClose: (reason: CloseReason, output?: OutputLimit) => void,
  endpoint: OutputLimit["endpoint"],
  messageType?: OutputLimit["messageType"],
  diagnostics?: () => RoutedOutputSnapshot,
  queued: "queued-output" | "sync-parts" = "queued-output",
  messageLimit = ROUTED_RAW_LIMIT,
  overflowBytes?: number,
): boolean {
  const tooLarge = size > messageLimit;
  // What a data socket holds beyond its bound: the bodies retained there,
  // and any unflushed socket bytes past the bound. Those socket bytes can
  // include records of the bodies retained there, counted twice, but the
  // sender passes the socket no more than its send window
  // (`ROUTER_SEND_WINDOW_BYTES`, plus one record) unacknowledged, so they
  // pass the bound only when it is under that window, and then by at most
  // the window: the room errs toward closing, never past its bound.
  let held: number | undefined;
  let beyond = false;
  let refused = tooLarge;
  if (queueLimit !== null && bufferedBytes + size > queueLimit) {
    held = overflowBytes === undefined
      ? undefined
      : overflowBytes + Math.max(0, bufferedBytes - queueLimit);
    beyond = held === undefined
      ? bufferedBytes === 0
      : held + size <= messageLimit;
    refused ||= !beyond;
  }
  if (refused) {
    // Socket accounting can change during close; keep this check's operands.
    rememberClose(
      "output-limit",
      Object.freeze({
        frameBytes: size,
        bufferedBytes,
        // A data socket's message without room under the bound is refused
        // for want of the room beyond it, which `messageLimit` bounds.
        limitBytes: tooLarge || queueLimit === null || held !== undefined
          ? messageLimit
          : queueLimit,
        endpoint,
        classification: tooLarge ? "single-message" : queued,
        ...(held === undefined ? {} : { overflowBytes: held }),
        ...(messageType === undefined ? {} : { messageType }),
        ...(diagnostics === undefined ? {} : { diagnostics: diagnostics() }),
      }),
    );
    safeClose(socket);
    throw new Error("Routed memory output limit");
  }
  return beyond;
}
