/**
 * Full-stack interactive demo server for `@commonfabric/compiled-runtime`,
 * wiring `CompiledProfileWorkspace`, `CompiledFabriChatWorkspace`,
 * `CompiledTopicsWorkspace`, and `CompiledLunchPollWorkspace` over on-disk WAL
 * `SqliteTupleStore`s alongside `WasmCoreEngine`, `SplitCfcEngine`,
 * `<TrustedSurface>` verification, and live WebSocket state broadcasts.
 */

import { dirname, fromFileUrl, join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
} from "../src/cfc/mod.ts";
import { compilePatternSource } from "../src/compiler/mod.ts";
import type { SkipAuditRecord } from "../src/ivm/mod.ts";
import {
  ALICE_DID,
  BOB_DID,
  CHARLIE_DID,
  type ChatRoomView,
  CompiledFabriChatWorkspace,
  CompiledLunchPollWorkspace,
  CompiledProfileWorkspace,
  CompiledTopicsWorkspace,
  FABRICHAT_QUICK_REACTIONS,
  JOIN_NEEDS_PROFILE,
  parseTopicsBoardSnapshot,
  PLAYER_COLORS,
  POLL_THEME,
  type TopicReferencedByResult,
  TOPICS_THEME,
  VISITOR_DID,
  VOTE_SWATCH,
  type VoteColor,
} from "../src/patterns/mod.ts";
import { runColdOpenSlice } from "../src/slices/cold-open-slice.ts";
import {
  loadTopicsBoardSnapshot,
  runFaithfulPatternsBenchmark,
} from "../src/slices/faithful-patterns-bench.ts";
import { runFederationSlice } from "../src/slices/federation-slice.ts";
import { runHeapProfileSlice } from "../src/slices/heap-profile-slice.ts";
import { SpaceSecurityPlane, SqliteTupleStore } from "../src/store/mod.ts";
import {
  createWorkCounters,
  type RelationSchema,
  type SeqNo,
  type StoredTuple,
  type WorkCounters,
} from "../src/types.ts";
import {
  computeDisclosureDigest,
  type DisclosedSlotSnapshot,
  DuplicateGestureConsumptionError,
  StaleDisclosureConflictError,
  StaleGestureFreshnessError,
  TrustedSurfaceHostChrome,
  TrustedSurfaceIntegrityError,
  TrustedSurfacePolicyError,
  TrustedSurfaceVerifier,
} from "../src/ui/mod.ts";
import {
  encodeBinaryTuple,
  getCompiledRuntimeWasmPath,
  WasmCoreEngine,
} from "../src/vm/mod.ts";

import { renderDemoHtml } from "./ui-html.ts";

const THIS_DIR = dirname(fromFileUrl(import.meta.url));
const EXPLAINER_PATH = join(
  THIS_DIR,
  "..",
  "..",
  "..",
  "docs",
  "plans",
  "compiled-relational-runtime-explainer.html",
);

const DISCLOSURE_SPACE_DID = "did:key:compiled-runtime-demo-disclosure";
const DISCLOSURE_PLAN_HASH =
  "blake3:1111111111111111111111111111111111111111111111111111111111111111";
const DISCLOSURE_REL_ID = 4;
const NOISE_REL_ID = 5;

/** Supported viewer session keys in the interactive demo switcher. */
export type ViewerKey = "alice" | "bob" | "charlie" | "visitor";
type S817Mode = "fail" | "shared" | "cleared";
type ChatCatalogFilter = "saved" | "archived";

const VIEWER_META: Readonly<
  Record<
    ViewerKey,
    {
      readonly key: ViewerKey;
      readonly did: string;
      readonly defaultLabel: string;
      readonly badge: string;
      readonly role: string;
    }
  >
> = {
  alice: {
    key: "alice",
    did: ALICE_DID,
    defaultLabel: "Alice Chen",
    badge: "TeamEng · Host",
    role: "Owner + TeamEng + LunchPoll Host",
  },
  bob: {
    key: "bob",
    did: BOB_DID,
    defaultLabel: "Bob Rivera",
    badge: "TeamEng",
    role: "Member + TeamEng",
  },
  charlie: {
    key: "charlie",
    did: CHARLIE_DID,
    defaultLabel: "Charlie Kim",
    badge: "External",
    role: "External Collaborator (No TeamEng)",
  },
  visitor: {
    key: "visitor",
    did: VISITOR_DID,
    defaultLabel: "New Visitor",
    badge: "Unprofiled",
    role: "New Visitor (Starts without #profile)",
  },
};

const DID_TO_KEY: Readonly<Record<string, ViewerKey>> = {
  [ALICE_DID]: "alice",
  [BOB_DID]: "bob",
  [CHARLIE_DID]: "charlie",
  [VISITOR_DID]: "visitor",
};

/** Configuration options accepted by {@link CompiledRuntimeDemoApp.create}. */
export interface DemoAppOptions {
  /** Optional directory for SQLite stores; uses a fresh temp dir if omitted. */
  readonly tempDir?: string;

  /**
   * Whether to preload the untracked local Topics board snapshot from disk on
   * startup when available (`false` by default).
   */
  readonly preloadLocalTopicsSnapshot?: boolean;
}

/** Options accepted by {@link startDemoServer}. */
export interface DemoServerOptions extends DemoAppOptions {
  /** Listening hostname (defaults to `127.0.0.1`). */
  readonly hostname?: string;

  /** Listening port (defaults to `8788`). */
  readonly port?: number;
}

interface StateQueryOptions {
  readonly viewer: ViewerKey;
  readonly roomId?: string;
  readonly topicId?: string;
  readonly tz: string;
  readonly s817Mode: S817Mode;
  readonly rttMs: number;
  readonly chatFilter: ChatCatalogFilter;
}

interface PreparedDisclosureSession {
  readonly renderSeq: SeqNo;
  readonly renderTimeSec: number;
  readonly baseDigest: string;
  readonly gestureNonce: string;
  readonly disclosedSlots: readonly DisclosedSlotSnapshot[];
  readonly boundArgumentSpecs: readonly {
    readonly argName: string;
    readonly relationId: number;
    readonly primaryKey: string;
    readonly slotId: number;
  }[];
}

interface LastOpTelemetry {
  readonly opName: string;
  readonly wasmExecUs: number;
  readonly walCommitMs: number;
  readonly ivmUpdateMs: number;
  readonly simulatedE2eMs: number;
  readonly counters: WorkCounters;
}

function createDisclosureSchemas(): {
  readonly disclosureSchema: RelationSchema;
  readonly noiseSchema: RelationSchema;
} {
  const disclosureSchema: RelationSchema = {
    relationId: DISCLOSURE_REL_ID,
    descriptorId: 1,
    name: "disclosure_targets",
    tableKind: "relation",
    primaryKeyFieldUids: [1],
    columns: [
      {
        slotId: 0,
        fieldUid: 1,
        name: "targetKey",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 1,
        fieldUid: 2,
        name: "summary",
        kind: "utf8",
        nullable: false,
      },
      {
        slotId: 2,
        fieldUid: 3,
        name: "recipientDid",
        kind: "utf8",
        nullable: false,
      },
      { slotId: 3, fieldUid: 4, name: "scope", kind: "utf8", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: [ALICE_DID],
  };

  const noiseSchema: RelationSchema = {
    relationId: NOISE_REL_ID,
    descriptorId: 1,
    name: "noise_commits",
    tableKind: "relation",
    primaryKeyFieldUids: [10],
    columns: [
      { slotId: 0, fieldUid: 10, name: "id", kind: "utf8", nullable: false },
      { slotId: 1, fieldUid: 11, name: "note", kind: "utf8", nullable: false },
    ],
    skipPolicy: "forbidden",
    sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
    announcedAcrossSpaces: false,
    writeAuthorizedPrincipals: ["*"],
  };

  return { disclosureSchema, noiseSchema };
}

function buildDisclosureTuple(
  schema: RelationSchema,
  targetKey: string,
  summary: string,
  recipientDid: string,
  scope: string,
  seq: SeqNo,
  opIdx: number,
): StoredTuple {
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: schema.relationId,
    descriptorId: schema.descriptorId,
    primaryKey: targetKey,
    createdSeq: seq,
    opIdx,
    updatedSeq: seq,
    header: createRowLabelHeader(),
    slots: [
      {
        slotId: 0,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 1,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 2,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 3,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
    ],
    values: [targetKey, summary, recipientDid, scope],
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical, schema.columns),
  };
}

function buildNoiseTuple(
  schema: RelationSchema,
  id: string,
  note: string,
  seq: SeqNo,
  opIdx: number,
): StoredTuple {
  const logical: Omit<StoredTuple, "encodedBytes"> = {
    relationId: schema.relationId,
    descriptorId: schema.descriptorId,
    primaryKey: id,
    createdSeq: seq,
    opIdx,
    updatedSeq: seq,
    header: createRowLabelHeader(),
    slots: [
      {
        slotId: 0,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
      {
        slotId: 1,
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        lastSlotWriteSeq: seq,
      },
    ],
    values: [id, note],
  };
  return {
    ...logical,
    encodedBytes: encodeBinaryTuple(logical, schema.columns),
  };
}

function stringifyJson(payload: unknown): string {
  return JSON.stringify(
    payload,
    (_key, value: unknown) => typeof value === "bigint" ? `${value}n` : value,
  );
}

function jsonResponse(payload: unknown, status = 200): Response {
  return new Response(stringifyJson(payload), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

async function parseJsonObject(
  request: Request,
): Promise<Record<string, unknown>> {
  const raw: unknown = await request.json();
  if (!isObjectNotArray(raw)) {
    throw new Error("Expected JSON object request body");
  }
  return raw;
}

function readOptStr(
  obj: Record<string, unknown>,
  key: string,
): string | undefined {
  const v = obj[key];
  return typeof v === "string" ? v : undefined;
}

function readStr(
  obj: Record<string, unknown>,
  key: string,
  fallback = "",
): string {
  const v = obj[key];
  return typeof v === "string" ? v : fallback;
}

function readBool(
  obj: Record<string, unknown>,
  key: string,
  fallback = false,
): boolean {
  const v = obj[key];
  return typeof v === "boolean" ? v : fallback;
}

function readNum(
  obj: Record<string, unknown>,
  key: string,
  fallback: number,
): number {
  const v = obj[key];
  return typeof v === "number" && Number.isFinite(v) ? v : fallback;
}

function readStrArray(
  obj: Record<string, unknown>,
  key: string,
): string[] {
  const v = obj[key];
  if (!Array.isArray(v)) return [];
  const out: string[] = [];
  for (const item of v) {
    if (typeof item === "string") out.push(item);
  }
  return out;
}

function parseViewerKey(val: unknown): ViewerKey {
  if (
    val === "alice" || val === "bob" || val === "charlie" || val === "visitor"
  ) {
    return val;
  }
  if (typeof val === "string" && val in DID_TO_KEY) {
    return DID_TO_KEY[val];
  }
  return "alice";
}

function resolvePrincipalDid(val: unknown): string {
  if (typeof val === "string" && val.startsWith("did:")) {
    return val;
  }
  return VIEWER_META[parseViewerKey(val)].did;
}

function parseVoteColor(val: unknown): VoteColor {
  if (val === "green" || val === "yellow" || val === "red") {
    return val;
  }
  throw new Error(
    `Invalid voteType "${String(val)}"; expected green|yellow|red`,
  );
}

function clampRttMs(val: unknown): number {
  if (typeof val !== "number" || !Number.isFinite(val)) {
    return 50;
  }
  return Math.max(0, Math.min(500, val));
}

function parseS817Mode(val: unknown): S817Mode {
  if (val === "shared" || val === "cleared") {
    return val;
  }
  return "fail";
}

function parseChatFilter(val: unknown): ChatCatalogFilter {
  return val === "archived" ? "archived" : "saved";
}

function parseTimeZone(val: unknown): string {
  if (typeof val !== "string" || val.trim().length === 0) {
    return "UTC";
  }
  const clean = val.trim();
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: clean });
    return clean;
  } catch {
    return "UTC";
  }
}

function defaultStateOptions(): StateQueryOptions {
  return {
    viewer: "alice",
    tz: "UTC",
    s817Mode: "fail",
    rttMs: 50,
    chatFilter: "saved",
  };
}

function stateOptionsFromRecord(
  obj: Record<string, unknown>,
): StateQueryOptions {
  const roomId = readOptStr(obj, "roomId");
  const topicId = readOptStr(obj, "topicId");
  return {
    viewer: parseViewerKey(obj.viewer),
    ...(roomId !== undefined && roomId.length > 0 ? { roomId } : {}),
    ...(topicId !== undefined && topicId.length > 0 ? { topicId } : {}),
    tz: parseTimeZone(obj.tz),
    s817Mode: parseS817Mode(obj.s817Mode),
    rttMs: clampRttMs(obj.rttMs),
    chatFilter: parseChatFilter(obj.chatFilter),
  };
}

function stateOptionsFromUrl(url: URL): StateQueryOptions {
  const roomId = url.searchParams.get("roomId") ?? undefined;
  const topicId = url.searchParams.get("topicId") ?? undefined;
  return {
    viewer: parseViewerKey(url.searchParams.get("viewer")),
    ...(roomId !== undefined && roomId.length > 0 ? { roomId } : {}),
    ...(topicId !== undefined && topicId.length > 0 ? { topicId } : {}),
    tz: parseTimeZone(url.searchParams.get("tz")),
    s817Mode: parseS817Mode(url.searchParams.get("s817Mode")),
    rttMs: clampRttMs(Number(url.searchParams.get("rttMs") ?? "50")),
    chatFilter: parseChatFilter(url.searchParams.get("chatFilter")),
  };
}

/**
 * Minimal WebSocket-compatible push channel accepted by
 * {@link CompiledRuntimeDemoApp.attachSocket}.
 */
export interface DemoSocket {
  readonly readyState: number;
  send(data: string): void;
  close(): void;
  addEventListener(
    type: "open" | "close" | "error",
    listener: (event: Event) => void,
  ): void;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent) => void,
  ): void;
}

/**
 * Full-stack compiled relational runtime demo application backing HTTP APIs,
 * WebSocket broadcasts, and the faithful `ProfileHome`, `FabriChat`, `Topics`,
 * and `Cozy Lunch Poll` workspaces.
 */
export class CompiledRuntimeDemoApp {
  readonly #tempDir: string;
  readonly #ownsTempDir: boolean;
  readonly #dbPaths: readonly string[];
  readonly #profiles: CompiledProfileWorkspace;
  readonly #chat: CompiledFabriChatWorkspace;
  readonly #topics: CompiledTopicsWorkspace;
  readonly #poll: CompiledLunchPollWorkspace;
  readonly #disclosureStore: SqliteTupleStore;
  readonly #disclosureSchema: RelationSchema;
  readonly #noiseSchema: RelationSchema;
  readonly #securityPlane: SpaceSecurityPlane;
  readonly #chrome = new TrustedSurfaceHostChrome();
  readonly #verifier = new TrustedSurfaceVerifier();
  readonly #wasm: WasmCoreEngine;
  readonly #wasmBytes: number;
  readonly #wasmLinearMemoryInitBytes: number;
  readonly #preparedSessions = new Map<string, PreparedDisclosureSession>();
  readonly #wsClients = new Map<DemoSocket, StateQueryOptions>();
  readonly #skipAuditHistory: SkipAuditRecord[] = [];

  #clockSec = 1_765_100_100;
  #opCounter = 1;
  #lastOp: LastOpTelemetry = {
    opName: "seed_init",
    wasmExecUs: 0,
    walCommitMs: 0,
    ivmUpdateMs: 0,
    simulatedE2eMs: 50,
    counters: createWorkCounters(),
  };
  #closed = false;

  private constructor(params: {
    readonly tempDir: string;
    readonly ownsTempDir: boolean;
    readonly dbPaths: readonly string[];
    readonly profiles: CompiledProfileWorkspace;
    readonly chat: CompiledFabriChatWorkspace;
    readonly topics: CompiledTopicsWorkspace;
    readonly poll: CompiledLunchPollWorkspace;
    readonly disclosureStore: SqliteTupleStore;
    readonly disclosureSchema: RelationSchema;
    readonly noiseSchema: RelationSchema;
    readonly securityPlane: SpaceSecurityPlane;
    readonly wasm: WasmCoreEngine;
    readonly wasmBytes: number;
    readonly wasmLinearMemoryInitBytes: number;
  }) {
    this.#tempDir = params.tempDir;
    this.#ownsTempDir = params.ownsTempDir;
    this.#dbPaths = params.dbPaths;
    this.#profiles = params.profiles;
    this.#chat = params.chat;
    this.#topics = params.topics;
    this.#poll = params.poll;
    this.#disclosureStore = params.disclosureStore;
    this.#disclosureSchema = params.disclosureSchema;
    this.#noiseSchema = params.noiseSchema;
    this.#securityPlane = params.securityPlane;
    this.#wasm = params.wasm;
    this.#wasmBytes = params.wasmBytes;
    this.#wasmLinearMemoryInitBytes = params.wasmLinearMemoryInitBytes;
  }

  /**
   * Initializes all 4 faithful compiled pattern workspaces plus the
   * `<TrustedSurface>` witness store on disk inside `tempDir`.
   */
  static async create(
    options: DemoAppOptions = {},
  ): Promise<CompiledRuntimeDemoApp> {
    const ownsTempDir = options.tempDir === undefined;
    const tempDir = options.tempDir ??
      Deno.makeTempDirSync({ prefix: "cf-compiled-demo-" });

    const profilesDb = join(tempDir, "profiles.sqlite");
    const chatDb = join(tempDir, "fabrichat.sqlite");
    const topicsDb = join(tempDir, "topics.sqlite");
    const pollDb = join(tempDir, "lunch-poll.sqlite");
    const disclosureDb = join(tempDir, "disclosure.sqlite");

    const profiles = await CompiledProfileWorkspace.create({
      dbPath: profilesDb,
    });
    const chat = await CompiledFabriChatWorkspace.create({
      profiles,
      dbPath: chatDb,
    });
    const topics = await CompiledTopicsWorkspace.create({
      profiles,
      dbPath: topicsDb,
    });
    if (options.preloadLocalTopicsSnapshot === true) {
      const loaded = await loadTopicsBoardSnapshot();
      if (loaded.source === "file") {
        topics.importSnapshot(loaded.snapshot, { replaceExisting: true });
      }
    }
    const poll = await CompiledLunchPollWorkspace.create({
      profiles,
      dbPath: pollDb,
    });

    const wasmStat = await Deno.stat(getCompiledRuntimeWasmPath());
    const wasm = await WasmCoreEngine.create();
    const steadyMem = wasm.memoryMetrics();

    const disclosureStore = new SqliteTupleStore({
      spaceDid: DISCLOSURE_SPACE_DID,
      dbPath: disclosureDb,
    });
    const { disclosureSchema, noiseSchema } = createDisclosureSchemas();
    disclosureStore.registerSchema(disclosureSchema);
    disclosureStore.registerSchema(noiseSchema);

    const securityPlane = new SpaceSecurityPlane();
    securityPlane.grantAcl(ALICE_DID, "owner");
    securityPlane.addGrant({
      grantId: "grant-demo-disclose",
      granteeDid: ALICE_DID,
      resource: "space:disclosure",
      expiresAtSec: 2_000_000_000,
    });

    const targetTuple = buildDisclosureTuple(
      disclosureSchema,
      "@top/7",
      "Target: Cross-Space Backlinks & Audited Skip Demo — Public Summary",
      BOB_DID,
      "read:crossrefs",
      1,
      0,
    );
    disclosureStore.commitWave({
      eventId: "disclosure-seed",
      actorDid: ALICE_DID,
      timeSec: 1_765_100_000,
      partition: { kind: "space" },
      deltas: [{
        relationId: DISCLOSURE_REL_ID,
        tuple: targetTuple,
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });

    return new CompiledRuntimeDemoApp({
      tempDir,
      ownsTempDir,
      dbPaths: [profilesDb, chatDb, topicsDb, pollDb, disclosureDb],
      profiles,
      chat,
      topics,
      poll,
      disclosureStore,
      disclosureSchema,
      noiseSchema,
      securityPlane,
      wasm,
      wasmBytes: steadyMem.moduleByteLength ?? wasmStat.size,
      wasmLinearMemoryInitBytes: steadyMem.linearMemoryByteLength,
    });
  }

  //
  // Instance members
  //

  /** Temporary directory holding the on-disk SQLite WAL databases. */
  get tempDir(): string {
    return this.#tempDir;
  }

  /** Active connected WebSocket client count. */
  get webSocketClientCount(): number {
    return this.#wsClients.size;
  }

  /**
   * Attaches a WebSocket-compatible push channel to receive live state
   * snapshots without requiring an HTTP upgrade socket.
   */
  attachSocket(
    socket: DemoSocket,
    query: Record<string, unknown> = {},
  ): void {
    this.#attachWebSocket(socket, stateOptionsFromRecord(query));
  }

  /**
   * Dispatches an incoming HTTP or WebSocket upgrade `Request` against the
   * compiled relational runtime without requiring network sockets.
   */
  async handleRequest(request: Request): Promise<Response> {
    if (this.#closed) {
      return jsonResponse({ ok: false, error: "Demo app is closed" }, 503);
    }
    const url = new URL(request.url);
    const path = url.pathname;
    const method = request.method.toUpperCase();

    try {
      if (method === "GET" && path === "/") {
        return new Response(renderDemoHtml(), {
          status: 200,
          headers: { "content-type": "text/html; charset=utf-8" },
        });
      }

      if (method === "GET" && path === "/explainer") {
        const html = await Deno.readTextFile(EXPLAINER_PATH);
        return new Response(html, {
          status: 200,
          headers: { "content-type": "text/html; charset=utf-8" },
        });
      }

      if (method === "GET" && path === "/ws") {
        const upgrade = request.headers.get("upgrade");
        if (upgrade === null || upgrade.toLowerCase() !== "websocket") {
          return new Response("Upgrade: websocket required", { status: 426 });
        }
        const { socket, response } = Deno.upgradeWebSocket(request);
        this.#attachWebSocket(socket, stateOptionsFromUrl(url));
        return response;
      }

      if (method === "GET" && path === "/api/state") {
        return jsonResponse(this.#buildStateSnapshot(stateOptionsFromUrl(url)));
      }

      if (method === "GET" && path === "/api/topics/survey") {
        const viewerDid = resolvePrincipalDid(url.searchParams.get("viewer"));
        const limit = Number(url.searchParams.get("limit") ?? "217");
        const safeLimit = Number.isFinite(limit)
          ? Math.max(1, Math.min(10_000, Math.floor(limit)))
          : 217;
        const t0 = performance.now();
        const items = this.#topics.surveyIndex(viewerDid, safeLimit);
        const surveyMs = performance.now() - t0;
        const wireBytes = new TextEncoder().encode(JSON.stringify(items))
          .length;
        return jsonResponse({
          ok: true,
          count: items.length,
          surveyMs,
          wireBytes,
          items,
        });
      }

      if (method === "POST") {
        const body = await parseJsonObject(request);
        return jsonResponse(await this.#dispatchPost(path, body));
      }

      return jsonResponse(
        { ok: false, error: `Unknown route: ${method} ${path}` },
        404,
      );
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      return jsonResponse({ ok: false, error: message }, 400);
    }
  }

  /** Closes all SQLite stores, WebSockets, and owned temporary directory. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const ws of this.#wsClients.keys()) {
      try {
        ws.close();
      } catch {
        // Ignore already-closed sockets during teardown.
      }
    }
    this.#wsClients.clear();
    this.#poll.close();
    this.#topics.close();
    this.#chat.close();
    this.#profiles.close();
    this.#disclosureStore.close();
    if (this.#ownsTempDir) {
      Deno.removeSync(this.#tempDir, { recursive: true });
    }
  }

  async #dispatchPost(
    path: string,
    body: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    switch (path) {
      // Profiles & ShareInbox
      case "/api/profile/create":
        return this.#handleProfileCreate(body);
      case "/api/profile/edit":
        return this.#handleProfileEdit(body);
      case "/api/profile/link/add":
        return this.#handleProfileLinkAdd(body);
      case "/api/profile/link/remove":
        return this.#handleProfileLinkRemove(body);
      case "/api/profile/spoof":
        return this.#handleProfileSpoof(body);
      case "/api/profile/inbox/accept":
        return this.#handleInboxAccept(body);
      case "/api/profile/inbox/dismiss":
        return this.#handleInboxDismiss(body);

      // FabriChat
      case "/api/chat/send":
        return this.#handleChatSend(body);
      case "/api/chat/edit":
        return this.#handleChatEdit(body);
      case "/api/chat/delete":
        return this.#handleChatDelete(body);
      case "/api/chat/obliterate":
        return this.#handleChatObliterate(body);
      case "/api/chat/react":
        return this.#handleChatReact(body);
      case "/api/chat/room/create":
        return this.#handleChatRoomCreate(body);
      case "/api/chat/room/dm":
        return this.#handleChatOpenDm(body);
      case "/api/chat/room/join":
        return this.#handleChatRoomJoin(body);
      case "/api/chat/room/retitle":
        return this.#handleChatRoomRetitle(body);
      case "/api/chat/room/archive":
        return this.#handleChatRoomArchive(body);
      case "/api/chat/room/add-member":
        return this.#handleChatAddMember(body);
      case "/api/chat/thread/retitle":
        return this.#handleChatThreadRetitle(body);

      // Topics
      case "/api/topics/submit":
        return this.#handleTopicSubmit(body);
      case "/api/topics/add":
        return this.#handleTopicAdd(body);
      case "/api/topics/set-title":
        return this.#handleTopicSetTitle(body);
      case "/api/topics/set-body":
        return this.#handleTopicSetBody(body);
      case "/api/topics/link/add":
        return this.#handleTopicLinkAdd(body);
      case "/api/topics/link/remove":
        return this.#handleTopicLinkRemove(body);
      case "/api/topics/comment/add":
        return this.#handleTopicCommentAdd(body);
      case "/api/topics/comment/edit":
        return this.#handleTopicCommentEdit(body);
      case "/api/topics/comment/remove":
        return this.#handleTopicCommentRemove(body);
      case "/api/topics/mention":
        return this.#handleTopicMention(body);
      case "/api/topics/unmention":
        return this.#handleTopicUnmention(body);
      case "/api/topics/seed":
        return this.#handleTopicsSeed(body);
      case "/api/topics/import-snapshot":
        return await this.#handleTopicsImportSnapshot(body);

      // Cozy Lunch Poll
      case "/api/poll/join":
        return this.#handlePollJoin(body);
      case "/api/poll/claim-host":
        return this.#handlePollClaimHost(body);
      case "/api/poll/vote":
        return this.#handlePollVote(body);
      case "/api/poll/option/add":
        return this.#handlePollOptionAdd(body);
      case "/api/poll/option/remove":
        return this.#handlePollOptionRemove(body);
      case "/api/poll/reset-votes":
        return this.#handlePollResetVotes(body);
      case "/api/poll/log-visit":
        return this.#handlePollLogVisit(body);
      case "/api/poll/history/remove":
        return this.#handlePollHistoryRemove(body);
      case "/api/poll/history/clear":
        return this.#handlePollHistoryClear(body);
      case "/api/poll/burst":
        return this.#handlePollBurst(body);

      // Compiler, <TrustedSurface> witness cone & Benchmarks
      case "/api/compile":
        return this.#handleCompile(body);
      case "/api/trusted-prepare":
        return this.#handleTrustedPrepare();
      case "/api/trusted-noise":
        return this.#handleTrustedNoise(body);
      case "/api/trusted-tamper":
        return this.#handleTrustedTamper();
      case "/api/trusted-verify":
        return this.#handleTrustedVerify(body);
      case "/api/bench-cold-load":
        return await this.#handleBenchColdLoad();
      case "/api/bench-federation":
        return await this.#handleBenchFederation();
      case "/api/bench-heap":
        return await this.#handleBenchHeap();
      case "/api/bench-faithful-patterns":
        return await this.#handleBenchFaithfulPatterns();
      default:
        throw new Error(`Unknown route: POST ${path}`);
    }
  }

  //
  // ProfileHome & ShareInbox handlers
  //

  #handleProfileCreate(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer ?? "visitor");
    const name = readStr(body, "name");
    const avatar = readStr(body, "avatar", "🙂");
    const bio = readStr(body, "bio", "");
    const hasTeamEngClearance = readBool(body, "hasTeamEngClearance", false);

    const t0 = performance.now();
    const profile = this.#profiles.createProfile({
      principalDid: viewerDid,
      name,
      avatar,
      bio,
      hasTeamEngClearance,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "profile_create",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("profile-create");
    return { ok: true, profile, state };
  }

  #handleProfileEdit(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const ownerDid = body.ownerDid !== undefined
      ? resolvePrincipalDid(body.ownerDid)
      : actorDid;

    const counters = createWorkCounters();
    const t0 = performance.now();
    const gesture = this.#profiles.verifyOwnerEditGesture(actorDid, ownerDid);

    let profile = this.#profiles.wishProfile(ownerDid);
    if (!profile) {
      throw new Error(`No ProfileHome exists for ${ownerDid}`);
    }
    const nextName = readOptStr(body, "name");
    if (nextName !== undefined && nextName.trim() !== profile.name) {
      profile = this.#profiles.setName(actorDid, ownerDid, nextName, counters);
    }
    const nextAvatar = readOptStr(body, "avatar");
    if (nextAvatar !== undefined && nextAvatar.trim() !== profile.avatar) {
      profile = this.#profiles.setAvatar(
        actorDid,
        ownerDid,
        nextAvatar,
        counters,
      );
    }
    const nextBio = readOptStr(body, "bio");
    if (nextBio !== undefined && nextBio.trim() !== profile.bio) {
      profile = this.#profiles.setBio(actorDid, ownerDid, nextBio, counters);
    }
    const elapsedMs = performance.now() - t0;

    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "profile_edit",
      gesture.elapsedUs,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("profile-edit");
    return {
      ok: true,
      profile,
      verifyLatencyUs: gesture.elapsedUs,
      counters,
      state,
    };
  }

  #handleProfileLinkAdd(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const ownerDid = body.ownerDid !== undefined
      ? resolvePrincipalDid(body.ownerDid)
      : actorDid;
    const label = readStr(body, "label");
    const url = readStr(body, "url");

    const t0 = performance.now();
    const link = this.#profiles.addExternalLink(actorDid, ownerDid, label, url);
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "profile_link_add",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("profile-link-add");
    return { ok: true, link, state };
  }

  #handleProfileLinkRemove(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const ownerDid = body.ownerDid !== undefined
      ? resolvePrincipalDid(body.ownerDid)
      : actorDid;
    const linkId = readStr(body, "linkId");

    const t0 = performance.now();
    const removed = this.#profiles.removeExternalLink(
      actorDid,
      ownerDid,
      linkId,
    );
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = removed ? 1 : 0;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "profile_link_remove",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("profile-link-remove");
    return { ok: true, removed, state };
  }

  #handleProfileSpoof(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const targetDid = resolvePrincipalDid(body.targetDid);
    const avatar = readStr(body, "avatar", "🎭");
    const allowTamperedRecordForFaceTest = readBool(
      body,
      "allowTamperedRecordForFaceTest",
      false,
    );

    const t0 = performance.now();
    const result = this.#profiles.attemptForeignFaceWrite({
      actorDid,
      ownerDid: targetDid,
      avatar,
      allowTamperedRecordForFaceTest,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.cfcChecks = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp("profile_spoof", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    if (result.permitted) {
      this.#broadcastState("profile-spoof");
    }
    return {
      ok: true,
      permitted: result.permitted,
      ...(result.reason !== undefined ? { reason: result.reason } : {}),
      face: this.#profiles.profileFace(targetDid) ?? null,
      state,
    };
  }

  #handleInboxAccept(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const offerId = readStr(body, "offerId");

    const t0 = performance.now();
    const room = this.#chat.acceptRoomOffer({
      viewerPrincipal: viewerDid,
      offerId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 2;
    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      roomId: room.id,
    };
    this.#recordOp(
      "inbox_accept",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("inbox-accept");
    return { ok: true, room, state };
  }

  #handleInboxDismiss(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const offerId = readStr(body, "offerId");

    const t0 = performance.now();
    const offer = this.#profiles.dismissOffer(viewerDid, offerId);
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "inbox_dismiss",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("inbox-dismiss");
    return { ok: true, offer, state };
  }

  //
  // FabriChat handlers
  //

  #handleChatSend(body: Record<string, unknown>): Record<string, unknown> {
    const senderDid = resolvePrincipalDid(body.viewer);
    if (!this.#profiles.wishProfile(senderDid)) {
      throw new Error(
        "Sending messages requires a resolved #profile — create one first.",
      );
    }
    const roomId = readStr(body, "roomId");
    const text = readStr(body, "body");
    const replyToMessageId = readOptStr(body, "replyToMessageId");
    const threadRootId = readOptStr(body, "threadRootId");
    const threadTitle = readOptStr(body, "threadTitle");
    const alsoToMain = readBool(body, "alsoToMain", false);

    const counters = createWorkCounters();
    const t0 = performance.now();
    const message = this.#chat.sendMessage(
      {
        senderPrincipal: senderDid,
        roomId,
        body: text,
        ...(replyToMessageId ? { replyToMessageId } : {}),
        ...(threadRootId ? { threadRootId } : {}),
        ...(threadTitle ? { threadTitle } : {}),
        ...(threadRootId !== undefined ? { alsoToMain } : {}),
      },
      counters,
    );
    const elapsedMs = performance.now() - t0;

    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp("chat_send", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-send");
    return { ok: true, message, counters, state };
  }

  #handleChatEdit(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const messageId = readStr(body, "messageId");
    const newBody = readStr(body, "body");

    const t0 = performance.now();
    const message = this.#chat.editMessage({
      actorPrincipal: actorDid,
      roomId,
      messageId,
      newBody,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp("chat_edit", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-edit");
    return { ok: true, message, state };
  }

  #handleChatDelete(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const messageId = readStr(body, "messageId");

    const t0 = performance.now();
    const message = this.#chat.deleteMessage({
      actorPrincipal: actorDid,
      roomId,
      messageId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp("chat_delete", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-delete");
    return { ok: true, message, state };
  }

  #handleChatObliterate(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const messageId = readStr(body, "messageId");

    const t0 = performance.now();
    const message = this.#chat.obliterateMessage({
      actorPrincipal: actorDid,
      roomId,
      messageId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp(
      "chat_obliterate",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-obliterate");
    return { ok: true, message, state };
  }

  #handleChatReact(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    if (!this.#profiles.wishProfile(actorDid)) {
      throw new Error(
        "Reactions require a resolved #profile — create one first.",
      );
    }
    const roomId = readStr(body, "roomId");
    const messageId = readStr(body, "messageId");
    const emoji = readStr(body, "emoji");

    const t0 = performance.now();
    const result = this.#chat.toggleReaction({
      actorPrincipal: actorDid,
      roomId,
      messageId,
      emoji,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp("chat_react", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-react");
    return { ok: true, active: result.active, state };
  }

  #handleChatRoomCreate(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const creatorDid = resolvePrincipalDid(body.viewer);
    if (!this.#profiles.wishProfile(creatorDid)) {
      throw new Error("Creating a room requires a resolved #profile.");
    }
    const title = readStr(body, "title");
    const joinable = readBool(body, "joinable", true);
    const requiresTeamEng = readBool(body, "requiresTeamEng", false);
    const memberRaw = readStrArray(body, "memberViewers");
    const memberPrincipals = memberRaw.map((m) => resolvePrincipalDid(m));

    const t0 = performance.now();
    const room = this.#chat.startGroupRoom({
      creatorPrincipal: creatorDid,
      title,
      joinable,
      requiresTeamEng,
      memberPrincipals,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1 + memberPrincipals.length;
    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      roomId: room.id,
    };
    this.#recordOp(
      "chat_room_create",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-room-create");
    return { ok: true, room, state };
  }

  #handleChatOpenDm(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const counterpartDid = resolvePrincipalDid(body.counterpartViewer);
    if (!this.#profiles.wishProfile(viewerDid)) {
      throw new Error("Starting a 1:1 DM requires a resolved #profile.");
    }

    const t0 = performance.now();
    const room = this.#chat.openDirect({
      viewerPrincipal: viewerDid,
      counterpartPrincipal: counterpartDid,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      roomId: room.id,
    };
    this.#recordOp("chat_open_dm", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-open-dm");
    return { ok: true, room, state };
  }

  #handleChatRoomJoin(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const t0 = performance.now();
    const room = this.#chat.joinRoomByLink({
      viewerPrincipal: viewerDid,
      roomId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId: room.id });
    this.#recordOp("chat_join", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-join");
    return { ok: true, room, state };
  }

  #handleChatRoomRetitle(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const title = readStr(body, "title");

    const t0 = performance.now();
    const room = this.#chat.setRoomTitle({
      actorPrincipal: actorDid,
      roomId,
      title,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp("chat_retitle", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-retitle");
    return { ok: true, room, state };
  }

  #handleChatRoomArchive(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const archiveState = body.state === "archived" ? "archived" : "saved";
    this.#chat.setRoomArchiveState({
      viewerPrincipal: viewerDid,
      roomId,
      state: archiveState,
    });
    const stateOpts = stateOptionsFromRecord({
      ...body,
      chatFilter: archiveState,
    });
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-archive");
    return { ok: true, state };
  }

  #handleChatAddMember(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const targetDid = resolvePrincipalDid(body.targetViewer);

    const t0 = performance.now();
    const result = this.#chat.addMember({
      actorPrincipal: actorDid,
      roomId,
      targetPrincipal: targetDid,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 2;
    counters.cfcChecks = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    this.#recordOp(
      "chat_add_member",
      result.verifyLatencyUs,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-add-member");
    return {
      ok: true,
      verifyLatencyUs: result.verifyLatencyUs,
      state,
    };
  }

  #handleChatThreadRetitle(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const roomId = readStr(body, "roomId");
    const threadRootId = readStr(body, "threadRootId");
    const title = readStr(body, "title");

    const updated = this.#chat.setThreadTitle({
      actorPrincipal: actorDid,
      roomId,
      threadRootId,
      title,
    });
    const stateOpts = stateOptionsFromRecord({ ...body, roomId });
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("chat-thread-retitle");
    return { ok: true, title: updated, state };
  }

  //
  // Topics handlers
  //

  #handleTopicSubmit(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const title = readStr(body, "title");
    const topicBody = readStr(body, "body", "");
    const confidentiality = body.confidentiality === "team-eng"
      ? "team-eng"
      : "public";

    const counters = createWorkCounters();
    const t0 = performance.now();
    const topic = this.#topics.submitTopic(
      {
        actorDid,
        title,
        body: topicBody,
        confidentiality,
      },
      counters,
    );
    const elapsedMs = performance.now() - t0;

    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      topicId: topic.id,
    };
    this.#recordOp("topic_submit", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-submit");
    return { ok: true, topic, counters, state };
  }

  #handleTopicAdd(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const title = readStr(body, "title");
    const topicBody = readStr(body, "body", "");
    const agentName = readStr(body, "agentName");
    const confidentiality = body.confidentiality === "team-eng"
      ? "team-eng"
      : "public";

    const counters = createWorkCounters();
    const t0 = performance.now();
    const topic = this.#topics.addTopic(
      {
        actorDid,
        title,
        body: topicBody,
        agentName,
        confidentiality,
      },
      counters,
    );
    const elapsedMs = performance.now() - t0;

    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      topicId: topic.id,
    };
    this.#recordOp("topic_add_cli", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-add");
    return { ok: true, topic, counters, state };
  }

  #handleTopicSetTitle(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const title = readStr(body, "title");
    const agentName = readOptStr(body, "agentName");

    const t0 = performance.now();
    const topic = this.#topics.setTitle({
      actorDid,
      topicId,
      title,
      ...(agentName ? { agentName } : {}),
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_set_title",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-set-title");
    return { ok: true, topic, state };
  }

  #handleTopicSetBody(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const topicBody = readStr(body, "body");
    const agentName = readOptStr(body, "agentName");

    const t0 = performance.now();
    const topic = this.#topics.setBody({
      actorDid,
      topicId,
      body: topicBody,
      ...(agentName ? { agentName } : {}),
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_set_body",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-set-body");
    return { ok: true, topic, state };
  }

  #handleTopicLinkAdd(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const kind = readStr(body, "kind", "web");
    const url = readStr(body, "url");
    const label = readOptStr(body, "label");

    const t0 = performance.now();
    const link = this.#topics.addLink({
      actorDid,
      topicId,
      kind,
      url,
      ...(label ? { label } : {}),
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_link_add",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-link-add");
    return { ok: true, link, state };
  }

  #handleTopicLinkRemove(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const linkId = readStr(body, "linkId");

    const t0 = performance.now();
    const link = this.#topics.removeLink({ actorDid, topicId, linkId });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = link ? 1 : 0;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_link_remove",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-link-remove");
    return { ok: true, link, state };
  }

  #handleTopicCommentAdd(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const commentBody = readStr(body, "body");
    const agentName = readOptStr(body, "agentName");

    const t0 = performance.now();
    const comment = this.#topics.addComment({
      actorDid,
      topicId,
      body: commentBody,
      ...(agentName ? { agentName } : {}),
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_comment_add",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-comment-add");
    return { ok: true, comment, state };
  }

  #handleTopicCommentEdit(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const commentId = readStr(body, "commentId");
    const commentBody = readStr(body, "body");

    const t0 = performance.now();
    const comment = this.#topics.editComment({
      actorDid,
      topicId,
      commentId,
      body: commentBody,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_comment_edit",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-comment-edit");
    return { ok: true, comment, state };
  }

  #handleTopicCommentRemove(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const topicId = readStr(body, "topicId");
    const commentId = readStr(body, "commentId");

    const t0 = performance.now();
    const comment = this.#topics.removeComment({
      actorDid,
      topicId,
      commentId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = comment ? 1 : 0;
    const stateOpts = stateOptionsFromRecord({ ...body, topicId });
    this.#recordOp(
      "topic_comment_remove",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-comment-remove");
    return { ok: true, comment, state };
  }

  #handleTopicMention(body: Record<string, unknown>): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const sourceTopicId = readStr(body, "sourceTopicId");
    const targetTopicId = readStr(body, "targetTopicId");
    const note = readOptStr(body, "note");

    const t0 = performance.now();
    this.#topics.mention({
      actorDid,
      sourceTopicId,
      targetTopicId,
      ...(note ? { note } : {}),
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({
      ...body,
      topicId: sourceTopicId,
    });
    this.#recordOp("topic_mention", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-mention");
    return { ok: true, state };
  }

  #handleTopicUnmention(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const actorDid = resolvePrincipalDid(body.viewer);
    const sourceTopicId = readStr(body, "sourceTopicId");
    const targetTopicId = readStr(body, "targetTopicId");

    const t0 = performance.now();
    const retracted = this.#topics.unmention({
      actorDid,
      sourceTopicId,
      targetTopicId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = retracted ? 1 : 0;
    const stateOpts = stateOptionsFromRecord({
      ...body,
      topicId: sourceTopicId,
    });
    this.#recordOp(
      "topic_unmention",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topic-unmention");
    return { ok: true, retracted, state };
  }

  #handleTopicsSeed(body: Record<string, unknown>): Record<string, unknown> {
    const rawCount = readNum(body, "count", 2500);
    const count = Math.max(10, Math.min(10_000, Math.floor(rawCount)));
    const counters = createWorkCounters();
    const t0 = performance.now();
    const added = this.#topics.seedBulkTopics(count, counters);
    const seedMs = performance.now() - t0;

    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      `topics_seed_${added}`,
      0,
      seedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topics-seed");
    return { ok: true, added, seedMs, counters, state };
  }

  async #handleTopicsImportSnapshot(
    body: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    const rawSnapshot = body.snapshot;
    const loaded = rawSnapshot !== undefined
      ? {
        snapshot: parseTopicsBoardSnapshot(rawSnapshot),
        source: "provided" as const,
      }
      : await loadTopicsBoardSnapshot();
    const counters = createWorkCounters();
    const stats = this.#topics.importSnapshot(loaded.snapshot, {
      replaceExisting: true,
      counters,
    });

    const viewerDid = resolvePrincipalDid(body.viewer);
    const topActiveId = this.#topics.listActiveTopics(viewerDid, 1)[0]?.id ??
      "top/1";
    const stateOpts: StateQueryOptions = {
      ...stateOptionsFromRecord(body),
      topicId: topActiveId,
    };
    this.#recordOp(
      "topics_import_snapshot",
      0,
      stats.elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("topics-import-snapshot");
    return { ok: true, source: loaded.source, stats, counters, state };
  }

  //
  // Cozy Lunch Poll handlers
  //

  #handlePollJoin(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const t0 = performance.now();
    const result = this.#poll.joinAs(viewerDid);
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = result.joined ? 1 : 0;
    counters.rowsVisited = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp("poll_join", 0, elapsedMs, 0, stateOpts.rttMs, counters);
    const state = this.#buildStateSnapshot(stateOpts);
    if (result.joined) {
      this.#broadcastState("poll-join");
    }
    return {
      ok: true,
      joined: result.joined,
      ...(result.joinMessage !== undefined
        ? { joinMessage: result.joinMessage }
        : {}),
      ...(result.participant !== undefined
        ? { participant: result.participant }
        : {}),
      state,
    };
  }

  #handlePollClaimHost(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const t0 = performance.now();
    const hostDid = this.#poll.claimHost(viewerDid);
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "poll_claim_host",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-claim-host");
    return { ok: true, hostDid, state };
  }

  #handlePollVote(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const optionId = readStr(body, "optionId");
    const voteType = parseVoteColor(body.voteType);

    const boardBefore = this.#poll.getPollView({ viewerDid });
    if (!boardBefore.participants.some((p) => p.profileDid === viewerDid)) {
      const joinResult = this.#poll.joinAs(viewerDid);
      if (!joinResult.joined) {
        const stateOpts = stateOptionsFromRecord(body);
        const state = this.#buildStateSnapshot(stateOpts);
        return {
          ok: false,
          errorCode: "JoinNeedsProfile",
          message: joinResult.joinMessage ?? JOIN_NEEDS_PROFILE,
          state,
        };
      }
    }

    const t0 = performance.now();
    const result = this.#poll.castVote({
      viewerPrincipal: viewerDid,
      optionId,
      voteType,
    });
    const elapsedMs = performance.now() - t0;

    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      `poll_vote_${result.action}`,
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      result.counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-vote");
    return {
      ok: true,
      voteKey: result.voteKey,
      action: result.action,
      counters: result.counters,
      state,
    };
  }

  #handlePollOptionAdd(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const title = readStr(body, "title");
    const t0 = performance.now();
    const option = this.#poll.addOption({
      viewerPrincipal: viewerDid,
      title,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "poll_option_add",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-option-add");
    return { ok: true, option, state };
  }

  #handlePollOptionRemove(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const optionId = readStr(body, "optionId");
    const t0 = performance.now();
    const removed = this.#poll.removeOption({
      viewerPrincipal: viewerDid,
      optionId,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = removed ? 1 : 0;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "poll_option_remove",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-option-remove");
    return { ok: true, removed, state };
  }

  #handlePollResetVotes(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const t0 = performance.now();
    const cleared = this.#poll.resetVotes({ viewerPrincipal: viewerDid });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = cleared > 0 ? 1 : 0;
    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      "poll_reset_votes",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-reset-votes");
    return { ok: true, cleared, state };
  }

  #handlePollLogVisit(body: Record<string, unknown>): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const optionId = readStr(body, "optionId");
    const wentAt = readOptStr(body, "wentAt");
    const timeZone = parseTimeZone(body.tz);

    const t0 = performance.now();
    const entry = this.#poll.logVisit({
      viewerPrincipal: viewerDid,
      optionId,
      ...(wentAt && wentAt.trim().length > 0 ? { wentAt: wentAt.trim() } : {}),
      timeZone,
    });
    const elapsedMs = performance.now() - t0;

    const counters = createWorkCounters();
    counters.walRecordsWritten = 1;
    const stateOpts = stateOptionsFromRecord({ ...body, tz: timeZone });
    this.#recordOp(
      "poll_log_visit",
      0,
      elapsedMs,
      0,
      stateOpts.rttMs,
      counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-log-visit");
    return { ok: true, entry, state };
  }

  #handlePollHistoryRemove(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const historyId = readStr(body, "historyId");
    const removed = this.#poll.removeHistoryEntry({
      viewerPrincipal: viewerDid,
      historyId,
    });
    const stateOpts = stateOptionsFromRecord(body);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-history-remove");
    return { ok: true, removed, state };
  }

  #handlePollHistoryClear(
    body: Record<string, unknown>,
  ): Record<string, unknown> {
    const viewerDid = resolvePrincipalDid(body.viewer);
    const cleared = this.#poll.clearHistory({ viewerPrincipal: viewerDid });
    const stateOpts = stateOptionsFromRecord(body);
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-history-clear");
    return { ok: true, cleared, state };
  }

  #handlePollBurst(body: Record<string, unknown>): Record<string, unknown> {
    const voters = Math.max(
      1,
      Math.min(50, Math.floor(readNum(body, "voters", 10))),
    );
    const options = Math.max(
      1,
      Math.min(10, Math.floor(readNum(body, "options", 10))),
    );
    const counters = createWorkCounters();
    const t0 = performance.now();
    const burst = this.#poll.runKeyedVoteBurst(voters, options, counters);
    const burstMs = performance.now() - t0;

    const stateOpts = stateOptionsFromRecord(body);
    this.#recordOp(
      `poll_burst_${burst.waveCount}`,
      0,
      burstMs,
      0,
      stateOpts.rttMs,
      burst.counters,
    );
    const state = this.#buildStateSnapshot(stateOpts);
    this.#broadcastState("poll-burst");
    return {
      ok: true,
      waveCount: burst.waveCount,
      committedSeq: burst.committedSeq,
      burstMs,
      perEventMs: burstMs / Math.max(1, burst.waveCount),
      counters: burst.counters,
      state,
    };
  }

  //
  // <TrustedSurface> witness-cone modal, compiler & benchmarks
  //

  #handleTrustedPrepare(): Record<string, unknown> {
    const t0 = performance.now();
    const tuple = this.#disclosureStore.getTuple(DISCLOSURE_REL_ID, "@top/7");
    if (tuple === undefined) {
      throw new Error("Target disclosure tuple @top/7 not found");
    }
    const renderSeq = this.#disclosureStore.headSeq();
    const renderTimeSec = this.#clockSec++;
    const gestureNonce = `nonce-demo-${this.#opCounter++}`;
    const summarySlot = tuple.slots[1];
    const recipientSlot = tuple.slots[2];
    const disclosedValue = String(tuple.values[1] ?? "");

    const disclosedSlots: readonly DisclosedSlotSnapshot[] = [
      {
        target: {
          relationId: DISCLOSURE_REL_ID,
          primaryKey: "@top/7",
          slotId: 1,
          slotRole: "disclosed",
        },
        value: disclosedValue,
        confId: summarySlot.confId,
        integId: summarySlot.integId,
      },
      {
        target: {
          relationId: DISCLOSURE_REL_ID,
          primaryKey: "@top/7",
          slotId: 2,
          slotRole: "bound-arg",
        },
        value: String(tuple.values[2] ?? ""),
        confId: recipientSlot.confId,
        integId: recipientSlot.integId,
      },
    ];

    const boundArgumentSpecs = [
      {
        argName: "summary",
        relationId: DISCLOSURE_REL_ID,
        primaryKey: "@top/7",
        slotId: 1,
      },
      {
        argName: "recipient",
        relationId: DISCLOSURE_REL_ID,
        primaryKey: "@top/7",
        slotId: 2,
      },
    ] as const;

    const disclosureDigest = computeDisclosureDigest({
      planHash: DISCLOSURE_PLAN_HASH,
      surfaceId: "ApproveTopicDisclosure",
      disclosedSlots,
      userInputValues: {},
      pickerRowKeys: [],
    });

    this.#preparedSessions.set(gestureNonce, {
      renderSeq,
      renderTimeSec,
      baseDigest: disclosureDigest,
      gestureNonce,
      disclosedSlots,
      boundArgumentSpecs,
    });
    const prepareUs = (performance.now() - t0) * 1000;

    return {
      ok: true,
      renderSeq,
      renderTimeSec,
      gestureNonce,
      disclosureDigest,
      disclosedValue,
      lastSlotWriteSeq: summarySlot.lastSlotWriteSeq,
      prepareUs,
      state: this.#buildStateSnapshot(defaultStateOptions()),
    };
  }

  #handleTrustedNoise(body: Record<string, unknown>): Record<string, unknown> {
    const rawCount = readNum(body, "count", 500);
    const count = Math.max(1, Math.min(2000, Math.floor(rawCount)));
    const nowSec = this.#clockSec++;
    const baseSeq = this.#disclosureStore.headSeq();
    const counters = createWorkCounters();
    const waves = [];

    for (let i = 0; i < count; i++) {
      const id = `noise-${this.#opCounter}-${i}`;
      const tuple = buildNoiseTuple(
        this.#noiseSchema,
        id,
        `Unrelated commit #${i}`,
        baseSeq + i + 1,
        i,
      );
      waves.push({
        eventId: id,
        actorDid: BOB_DID,
        timeSec: nowSec,
        partition: { kind: "space" } as const,
        deltas: [{ relationId: NOISE_REL_ID, tuple, weight: 1 as const }],
        stagedOutboxIntents: [],
      });
    }
    this.#opCounter += 1;

    const t0 = performance.now();
    this.#disclosureStore.commitGroup(waves, counters);
    const commitMs = performance.now() - t0;

    this.#recordOp(`trusted_noise_${count}`, 0, commitMs, 0, 50, counters);
    const state = this.#buildStateSnapshot(defaultStateOptions());
    this.#broadcastState("trusted-noise");

    return {
      ok: true,
      addedCommits: count,
      headSeq: this.#disclosureStore.headSeq(),
      commitMs,
      counters,
      state,
    };
  }

  #handleTrustedTamper(): Record<string, unknown> {
    const nowSec = this.#clockSec++;
    const nextSeq = this.#disclosureStore.headSeq() + 1;
    const counters = createWorkCounters();
    const tamperedTuple = buildDisclosureTuple(
      this.#disclosureSchema,
      "@top/7",
      `TAMPERED Summary at seq=${nextSeq} (Grant recipient altered!)`,
      CHARLIE_DID,
      "read:all_secrets",
      nextSeq,
      0,
    );

    const t0 = performance.now();
    this.#disclosureStore.commitWave(
      {
        eventId: `tamper-${this.#opCounter++}`,
        actorDid: ALICE_DID,
        timeSec: nowSec,
        partition: { kind: "space" },
        deltas: [{
          relationId: DISCLOSURE_REL_ID,
          tuple: tamperedTuple,
          weight: 1,
        }],
        stagedOutboxIntents: [],
      },
      counters,
    );
    const walCommitMs = performance.now() - t0;

    this.#recordOp("trusted_tamper", 0, walCommitMs, 0, 50, counters);
    const state = this.#buildStateSnapshot(defaultStateOptions());
    this.#broadcastState("trusted-tamper");

    return {
      ok: true,
      headSeq: this.#disclosureStore.headSeq(),
      walCommitMs,
      state,
    };
  }

  #handleTrustedVerify(body: Record<string, unknown>): Record<string, unknown> {
    const gestureNonce = readStr(body, "gestureNonce");
    const disclosureDigest = readStr(body, "disclosureDigest");
    const renderSeq = readNum(body, "renderSeq", -1);
    const userNote = readStr(body, "userNote").trim();

    const session = this.#preparedSessions.get(gestureNonce);
    if (session === undefined) {
      return {
        ok: false,
        errorCode: "MissingPreparedDisclosureError",
        message: "Unknown gestureNonce; prepare <TrustedSurface> first",
      };
    }
    if (
      session.renderSeq !== renderSeq ||
      session.baseDigest !== disclosureDigest
    ) {
      return {
        ok: false,
        errorCode: "StaleDisclosureConflictError",
        message: "Client renderSeq or disclosureDigest mismatch",
      };
    }

    const gestureTimeSec = this.#clockSec++;
    const commitTimeSec = gestureTimeSec + 1;
    const userInputValues: Readonly<Record<string, string>> =
      userNote.length > 0 ? { userNote } : {};

    try {
      const attestation = this.#chrome.renderAndAttest({
        planHash: DISCLOSURE_PLAN_HASH,
        surfaceId: "ApproveTopicDisclosure",
        sourceState: "confirmed",
        guardScope: "space",
        containsIframe: false,
        visualState: {
          chromeMode: "modal-dialog",
          isTopLayerDialog: true,
          isTrusted: true,
          dwellMs: 420,
          opacity: 1,
          hasAncestorTransformOrFilter: false,
          boundingRectStationary: true,
        },
        renderSeq: session.renderSeq,
        renderTimeSec: session.renderTimeSec,
        gestureTimeSec,
        actorDid: ALICE_DID,
        policyEpoch: 1,
        grantEpoch: 1,
        gestureNonce,
        disclosedSlots: session.disclosedSlots,
        userInputValues,
        boundArgumentSpecs: session.boundArgumentSpecs,
      });

      const counters = createWorkCounters();
      const verifyResult = this.#verifier.verifyGestureAtHead({
        attestation,
        store: this.#disclosureStore,
        commitTimeSec,
        livePolicyEpoch: 1,
        liveGrantEpoch: 1,
        endorsedPlanHashes: new Set([DISCLOSURE_PLAN_HASH]),
        securityPlane: this.#securityPlane,
        requiredRole: "owner",
        requiredGrantIds: ["grant-demo-disclose"],
        counters,
      });

      const grantSeq = this.#disclosureStore.headSeq() + 1;
      const grantTuple = buildDisclosureTuple(
        this.#disclosureSchema,
        `grant:${gestureNonce}`,
        String(verifyResult.verifiedBoundArgs.summary),
        String(verifyResult.verifiedBoundArgs.recipient),
        userNote.length > 0 ? userNote : "read:crossrefs",
        grantSeq,
        0,
      );
      const tWal0 = performance.now();
      const commitRes = this.#disclosureStore.commitWave(
        {
          eventId: `trusted-grant-${gestureNonce}`,
          actorDid: ALICE_DID,
          timeSec: commitTimeSec,
          partition: { kind: "space" },
          deltas: [{
            relationId: DISCLOSURE_REL_ID,
            tuple: grantTuple,
            weight: 1,
          }],
          stagedOutboxIntents: [],
        },
        counters,
      );
      const walCommitMs = performance.now() - tWal0;

      this.#recordOp(
        "trusted_verify",
        verifyResult.verificationLatencyUs,
        walCommitMs,
        0,
        50,
        counters,
      );
      const state = this.#buildStateSnapshot(defaultStateOptions());
      this.#broadcastState("trusted-verify");

      return {
        ok: true,
        verifyUs: verifyResult.verificationLatencyUs,
        committedGrantSeq: commitRes.committedSeq,
        disclosureDigest: verifyResult.disclosureDigest,
        counters,
        state,
      };
    } catch (err) {
      if (
        err instanceof StaleDisclosureConflictError ||
        err instanceof DuplicateGestureConsumptionError ||
        err instanceof StaleGestureFreshnessError ||
        err instanceof TrustedSurfaceIntegrityError ||
        err instanceof TrustedSurfacePolicyError
      ) {
        return {
          ok: false,
          errorCode: err.name,
          message: err.message,
        };
      }
      throw err;
    }
  }

  #handleCompile(body: Record<string, unknown>): Record<string, unknown> {
    const sourceText = readStr(body, "sourceText");
    if (sourceText.trim().length === 0) {
      throw new Error("sourceText must be non-empty");
    }
    const patternName = readStr(body, "patternName").trim() || "live-demo";
    const file = readStr(body, "file").trim() ||
      `patterns/demo/${patternName}.tsx`;

    const tCompile0 = performance.now();
    const bundle = compilePatternSource({
      file,
      sourceText,
      patternName,
    });
    const compileMs = performance.now() - tCompile0;

    const tVerify0 = performance.now();
    const verifications = bundle.functions.map((fn) => {
      const res = this.#wasm.verifyFunction(fn);
      return res.ok
        ? { name: fn.name, ok: true }
        : { name: fn.name, ok: false, code: res.code, message: res.message };
    });
    const wasmVerifyUs = (performance.now() - tVerify0) * 1000;

    return {
      ok: true,
      compileMs,
      wasmVerifyUs,
      bundle,
      verifications,
    };
  }

  async #handleBenchColdLoad(): Promise<Record<string, unknown>> {
    const benchDir = join(this.#tempDir, `bench-cold-${this.#opCounter++}`);
    Deno.mkdirSync(benchDir, { recursive: true });
    const t0 = performance.now();
    try {
      const report = await runColdOpenSlice({ pairs: 5, tempRoot: benchDir });
      return {
        ok: true,
        elapsedMs: performance.now() - t0,
        report,
      };
    } finally {
      Deno.removeSync(benchDir, { recursive: true });
    }
  }

  async #handleBenchFederation(): Promise<Record<string, unknown>> {
    const benchDir = join(this.#tempDir, `bench-fed-${this.#opCounter++}`);
    Deno.mkdirSync(benchDir, { recursive: true });
    const t0 = performance.now();
    try {
      const report = await runFederationSlice({ pairs: 5, tempRoot: benchDir });
      return {
        ok: true,
        elapsedMs: performance.now() - t0,
        report,
      };
    } finally {
      Deno.removeSync(benchDir, { recursive: true });
    }
  }

  async #handleBenchHeap(): Promise<Record<string, unknown>> {
    const benchDir = join(this.#tempDir, `bench-heap-${this.#opCounter++}`);
    Deno.mkdirSync(benchDir, { recursive: true });
    const t0 = performance.now();
    try {
      const report = await runHeapProfileSlice({
        scales: [100, 1_000, 5_000],
        multiSpaceCount: 30,
        wasmExecIterations: 2_500,
        burstHistoricalVotes: 2_500,
        tempRoot: benchDir,
      });
      return {
        ok: true,
        elapsedMs: performance.now() - t0,
        report,
      };
    } finally {
      Deno.removeSync(benchDir, { recursive: true });
    }
  }

  async #handleBenchFaithfulPatterns(): Promise<Record<string, unknown>> {
    const benchDir = join(
      this.#tempDir,
      `bench-faithful-${this.#opCounter++}`,
    );
    Deno.mkdirSync(benchDir, { recursive: true });
    const t0 = performance.now();
    try {
      const report = await runFaithfulPatternsBenchmark({
        sampleIterations: 5,
        tempRoot: benchDir,
      });
      return {
        ok: true,
        elapsedMs: performance.now() - t0,
        report,
      };
    } finally {
      Deno.removeSync(benchDir, { recursive: true });
    }
  }

  //
  // State snapshot & WebSocket broadcasting
  //

  #attachWebSocket(socket: DemoSocket, initialOpts: StateQueryOptions): void {
    this.#wsClients.set(socket, initialOpts);
    socket.addEventListener("open", () => {
      try {
        const opts = this.#wsClients.get(socket) ?? initialOpts;
        socket.send(
          stringifyJson({
            type: "state",
            event: "connected",
            state: this.#buildStateSnapshot(opts),
          }),
        );
      } catch {
        this.#wsClients.delete(socket);
      }
    });
    socket.addEventListener("message", (ev) => {
      try {
        const parsed: unknown = JSON.parse(String(ev.data));
        if (!isObjectNotArray(parsed)) return;
        if (parsed.type === "subscribe") {
          const nextOpts = stateOptionsFromRecord(parsed);
          this.#wsClients.set(socket, nextOpts);
          if (socket.readyState === WebSocket.OPEN) {
            socket.send(
              stringifyJson({
                type: "state",
                event: "subscribed",
                state: this.#buildStateSnapshot(nextOpts),
              }),
            );
          }
        }
      } catch {
        // Ignore malformed client WS messages.
      }
    });
    socket.addEventListener("close", () => {
      this.#wsClients.delete(socket);
    });
    socket.addEventListener("error", () => {
      this.#wsClients.delete(socket);
    });
  }

  #broadcastState(event: string): void {
    if (this.#wsClients.size === 0) return;
    for (const [ws, opts] of this.#wsClients.entries()) {
      if (ws.readyState === WebSocket.OPEN) {
        try {
          const payload = stringifyJson({
            type: "state",
            event,
            state: this.#buildStateSnapshot(opts),
          });
          ws.send(payload);
        } catch {
          this.#wsClients.delete(ws);
        }
      }
    }
  }

  #recordOp(
    opName: string,
    wasmExecUs: number,
    walCommitMs: number,
    ivmUpdateMs: number,
    rttMs: number,
    counters: WorkCounters,
  ): void {
    const simulatedE2eMs = rttMs + wasmExecUs / 1000 + walCommitMs +
      ivmUpdateMs;
    this.#lastOp = {
      opName,
      wasmExecUs,
      walCommitMs,
      ivmUpdateMs,
      simulatedE2eMs,
      counters,
    };
  }

  #measureSqliteDiskBytes(): number {
    let total = 0;
    for (const base of this.#dbPaths) {
      for (const suffix of ["", "-wal", "-shm"]) {
        try {
          total += Deno.statSync(`${base}${suffix}`).size;
        } catch {
          // Ignore missing WAL/SHM sidecar files before flush or checkpoint.
        }
      }
    }
    return total;
  }

  #buildStateSnapshot(opts: StateQueryOptions): Record<string, unknown> {
    const meta = VIEWER_META[opts.viewer];
    const viewerDid = meta.did;
    const viewerProfile = this.#profiles.wishProfile(viewerDid) ?? null;
    const viewerFace = this.#profiles.profileFace(viewerDid) ?? null;
    const viewerInbox = this.#profiles.listInboxOffers(viewerDid);

    const allViewers = (["alice", "bob", "charlie", "visitor"] as const).map(
      (key) => {
        const vm = VIEWER_META[key];
        const profile = this.#profiles.wishProfile(vm.did);
        const face = this.#profiles.profileFace(vm.did);
        const pendingOffers = this.#profiles.listInboxOffers(vm.did).filter(
          (o) => o.status === "pending",
        ).length;
        return {
          key,
          did: vm.did,
          name: profile?.name ?? vm.defaultLabel,
          avatar: face?.avatar ?? (key === "visitor" ? "👤" : "🙂"),
          hasProfile: profile !== undefined,
          hasTeamEngClearance: profile?.hasTeamEngClearance ?? false,
          verifiedIdentities: profile?.verifiedIdentities ?? [],
          pendingOffers,
          badge: vm.badge,
          role: vm.role,
        };
      },
    );

    // FabriChat snapshot
    const visibleRooms = this.#chat.listRooms(viewerDid, opts.chatFilter);
    const allVisibleRooms = this.#chat.listRooms(viewerDid);
    const activeRoomId = opts.roomId ?? allVisibleRooms[0]?.id ??
      "fabrichat-general";
    let roomView: ChatRoomView;
    try {
      roomView = this.#chat.getRoomView(activeRoomId, viewerDid, {
        windowLimit: 100,
      });
    } catch (err) {
      roomView = {
        status: "refused",
        reason: err instanceof Error ? err.message : String(err),
      };
    }

    // Topics snapshot
    const activeTopics = this.#topics.listActiveTopics(viewerDid, 50);
    const boardPull = this.#topics.pullBoardWindow(viewerDid);
    const selectedTopicId = opts.topicId ?? activeTopics[0]?.id ?? "top/1";
    const selectedTopic = this.#topics.getTopic(selectedTopicId, viewerDid) ??
      null;
    const mentionable = this.#topics.surveyIndex(viewerDid, 217).map((t) => ({
      id: t.id,
      title: t.title,
    }));

    const queryRowMode = opts.s817Mode === "cleared" ? "cleared" : "fail";
    const viewerReferencedBy = this.#topics.getReferencedBy(
      selectedTopicId,
      viewerDid,
      queryRowMode,
    );
    const aliceReferencedBy = this.#topics.getReferencedBy(
      selectedTopicId,
      ALICE_DID,
      queryRowMode,
    );
    const bobReferencedBy = this.#topics.getReferencedBy(
      selectedTopicId,
      BOB_DID,
      queryRowMode,
    );
    const charlieReferencedBy = this.#topics.getReferencedBy(
      selectedTopicId,
      CHARLIE_DID,
      queryRowMode,
    );

    for (
      const res of [
        viewerReferencedBy,
        aliceReferencedBy,
        bobReferencedBy,
        charlieReferencedBy,
      ]
    ) {
      if (res.status === "ok" && res.skipAuditRecord) {
        this.#recordSkipAudit(res.skipAuditRecord);
      }
    }

    const formatBacklinks = (
      res: TopicReferencedByResult,
      label: string,
    ): Record<string, unknown> => {
      const items = opts.s817Mode === "shared"
        ? res.items.filter((it) => it.kind !== "private-note")
        : res.items;
      return {
        label,
        status: res.status,
        ...(res.status === "refused" ? { reason: res.reason } : {}),
        items,
        skippedCount: res.status === "ok"
          ? (res.skipAuditRecord?.skippedStrataCount ?? 0)
          : 0,
        ...(res.status === "ok" && res.skipAuditRecord
          ? { skipAuditRecord: res.skipAuditRecord }
          : {}),
      };
    };

    // Lunch Poll snapshot
    const pollBoard = this.#poll.getPollView({
      viewerDid,
      timeZone: opts.tz,
    });
    const isJoined = pollBoard.participants.some((p) =>
      p.profileDid === viewerDid
    );
    const isAdmin = pollBoard.hostDid === viewerDid;

    // Disclosure snapshot
    const disclosureTuple = this.#disclosureStore.getTuple(
      DISCLOSURE_REL_ID,
      "@top/7",
    );
    const mem = Deno.memoryUsage();
    const wasmMem = this.#wasm.memoryMetrics();

    const profilesSeq = this.#profiles.tupleStore.headSeq();
    const chatSeq = this.#chat.tupleStore.headSeq();
    const topicsSeq = this.#topics.tupleStore.headSeq();
    const pollSeq = this.#poll.tupleStore.headSeq();
    const disclosureSeq = this.#disclosureStore.headSeq();
    const totalHeadSeq = profilesSeq + chatSeq + topicsSeq + pollSeq +
      disclosureSeq;

    return {
      viewerKey: opts.viewer,
      viewerDid,
      viewerMeta: meta,
      viewerProfile,
      viewerFace,
      viewerInbox,
      allViewers,
      allProfiles: this.#profiles.listProfiles(),
      rttMs: opts.rttMs,
      s817Mode: opts.s817Mode,
      themes: {
        topics: TOPICS_THEME,
        lunchPoll: POLL_THEME,
      },
      fabrichat: {
        filter: opts.chatFilter,
        rooms: visibleRooms,
        allVisibleRooms,
        activeRoomId,
        roomView,
        quickReactions: FABRICHAT_QUICK_REACTIONS,
        canSend: viewerProfile !== null &&
          (roomView.status === "ok" ? roomView.canSend : false),
      },
      topics: {
        topics: activeTopics,
        totalTopicCount: this.#topics.totalTopicCount,
        boardPull,
        nextSeqNumber: this.#topics.nextSeqNumber,
        selectedTopicId,
        selectedTopic,
        mentionable,
        s817Mode: opts.s817Mode,
        referencedBy: viewerReferencedBy,
        s817Comparison: {
          activeMode: opts.s817Mode,
          topicId: selectedTopicId,
          alice: formatBacklinks(aliceReferencedBy, "Alice (Owner + TeamEng)"),
          bob: formatBacklinks(bobReferencedBy, "Bob (TeamEng)"),
          charlie: formatBacklinks(
            charlieReferencedBy,
            "Charlie (External Collaborator)",
          ),
          skipAuditLog: this.#skipAuditHistory.slice(-20),
        },
      },
      lunchPoll: {
        board: pollBoard,
        isJoined,
        isAdmin,
        timeZone: opts.tz,
        voteSwatch: VOTE_SWATCH,
        playerColors: PLAYER_COLORS,
      },
      metrics: {
        headSeq: totalHeadSeq,
        storeSeqs: {
          profiles: profilesSeq,
          fabrichat: chatSeq,
          topics: topicsSeq,
          lunchPoll: pollSeq,
          disclosure: disclosureSeq,
        },
        profileUserSeq: this.#profiles.tupleStore.userHeadSeq(viewerDid),
        aliceUserSeq: this.#topics.tupleStore.userHeadSeq(ALICE_DID) +
          this.#profiles.tupleStore.userHeadSeq(ALICE_DID),
        ltHashHex: this.#topics.tupleStore.currentLtHashHex(),
        mmrRootHex: this.#topics.tupleStore.currentMmrRootHex(),
        wasmBytes: this.#wasmBytes,
        wsClients: this.#wsClients.size,
      },
      memory: {
        v8HeapUsedBytes: mem.heapUsed,
        v8HeapTotalBytes: mem.heapTotal,
        rssBytes: mem.rss,
        externalBytes: mem.external,
        wasmBinaryBytes: wasmMem.moduleByteLength ?? this.#wasmBytes,
        wasmLinearMemoryBytes: wasmMem.linearMemoryByteLength,
        wasmLinearMemoryGrowthBytes: wasmMem.linearMemoryByteLength -
          this.#wasmLinearMemoryInitBytes,
        sqliteDiskBytes: this.#measureSqliteDiskBytes(),
        gcExposed: typeof Reflect.get(globalThis, "gc") === "function",
      },
      lastOp: this.#lastOp,
      trustedSnapshot: {
        disclosedValue: String(disclosureTuple?.values[1] ?? ""),
        recipientDid: String(disclosureTuple?.values[2] ?? ""),
        lastSlotWriteSeq: disclosureTuple?.slots[1]?.lastSlotWriteSeq ?? 0,
        headSeq: disclosureSeq,
        consumedNoncesCount: this.#verifier.consumedNonceCount,
      },
    };
  }

  #recordSkipAudit(record: SkipAuditRecord): void {
    const prev = this.#skipAuditHistory[this.#skipAuditHistory.length - 1];
    if (
      prev &&
      prev.queryId === record.queryId &&
      prev.viewerPrincipal === record.viewerPrincipal &&
      prev.skippedStrataCount === record.skippedStrataCount
    ) {
      return;
    }
    this.#skipAuditHistory.push(record);
    if (this.#skipAuditHistory.length > 50) {
      this.#skipAuditHistory.shift();
    }
  }
}

/** Creates and initializes a {@link CompiledRuntimeDemoApp} instance. */
export async function createDemoApp(
  options: DemoAppOptions = {},
): Promise<CompiledRuntimeDemoApp> {
  return await CompiledRuntimeDemoApp.create(options);
}

/**
 * Starts the HTTP + WebSocket demo server bound to `hostname:port`
 * (`127.0.0.1:8788` by default).
 */
export async function startDemoServer(
  options: DemoServerOptions = {},
): Promise<{
  readonly app: CompiledRuntimeDemoApp;
  readonly server: Deno.HttpServer<Deno.NetAddr>;
}> {
  const app = await CompiledRuntimeDemoApp.create(options);
  const hostname = options.hostname ?? "127.0.0.1";
  const port = options.port ?? 8788;
  const server = Deno.serve(
    { hostname, port },
    (request) => app.handleRequest(request),
  );
  return { app, server };
}

if (import.meta.main) {
  await startDemoServer({ preloadLocalTopicsSnapshot: true });
}
