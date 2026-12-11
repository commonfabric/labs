/**
 * Pattern-agnostic interactive demo HTTP and WebSocket server for
 * `@commonfabric/compiled-runtime`, hosting ahead-of-time compiled `PlanBundle`
 * spaces inside `SpaceHost` over on-disk SQLite WAL stores with live
 * `EvaluatedSurfaceSnapshot` broadcasts and `.wasm` compiler inspection.
 */

import { dirname, fromFileUrl, isAbsolute, join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";

import { compilePatternSource } from "../src/compiler/mod.ts";
import {
  type DispatchHandlerResult,
  type EvaluatedSurfaceSnapshot,
  SpaceHost,
  type TrustedGestureOverride,
} from "../src/runtime/mod.ts";
import {
  createWorkCounters,
  type PlanBundle,
  type RowMode,
  type ScalarValue,
  type WorkCounters,
} from "../src/types.ts";
import type {
  DisclosedSlotSnapshot,
  TrustedChromeVisualState,
  TrustedSlotRole,
} from "../src/ui/mod.ts";
import { getCompiledRuntimeWasmPath, isCapabilityRef } from "../src/vm/mod.ts";
import { getCfUiBrowserBundle } from "./cf-ui-bundle.ts";
import {
  DEMO_IDENTITIES,
  DEMO_PATTERN_SPACES,
  type DemoIdentityConfig,
  type DemoSeedOptions,
  type DemoSpaceMountConfig,
  seedDefaultDemoSpaces,
} from "./seed.ts";
import { renderDemoHtml } from "./ui-html.ts";

const THIS_DIR = dirname(fromFileUrl(import.meta.url));
const PACKAGE_ROOT = join(THIS_DIR, "..");
const EXPLAINER_PATH = join(
  THIS_DIR,
  "..",
  "..",
  "..",
  "docs",
  "plans",
  "compiled-relational-runtime-explainer.html",
);
const EXPLAINER_10481_PATH = join(
  THIS_DIR,
  "..",
  "..",
  "..",
  "docs",
  "plans",
  "compiled-row-runtime-10481-explainer.html",
);
const TEXT_ENCODER = new TextEncoder();

const SURFACE_ROUTE_RE = /^\/api\/spaces\/([^/]+)\/surface$/;
const BUNDLE_ROUTE_RE = /^\/api\/spaces\/([^/]+)\/bundle$/;
const VIEW_ROUTE_RE = /^\/api\/spaces\/([^/]+)\/views\/([^/]+)$/;
const HANDLER_ROUTE_RE = /^\/api\/spaces\/([^/]+)\/handlers\/([^/]+)$/;

/** Per-space ahead-of-time compilation and `.wasm` verification metrics. */
export interface SpaceCompilationStat {
  /** Logical space identifier within `SpaceHost`. */
  readonly spaceId: string;

  /** Human-readable space title. */
  readonly title: string;

  /** Pattern module identifier from `PlanBundle.patternName`. */
  readonly patternName: string;

  /** Source file path or synthetic identifier compiled for this space. */
  readonly patternFile: string;

  /** UTF-8 byte length of the `.tsx` source text (`0` when pre-compiled). */
  readonly sourceBytes: number;

  /** Content-addressed BLAKE3 digest of the mounted `PlanBundle`. */
  readonly planHash: string;

  /** Ahead-of-time TypeScript/JSX compilation duration in milliseconds. */
  readonly compileMs: number;

  /** Safe-Rust `.wasm` `PlanVerifier` duration across all functions (`µs`). */
  readonly wasmVerifyUs: number;

  /** Whether every `TypedSsaFunction` passed `.wasm` verification. */
  readonly allFunctionsVerified: boolean;

  /** Count of relations and statements in `PlanBundle.relations`. */
  readonly relationCount: number;

  /** Count of `GraphOperator`s in `PlanBundle.operators`. */
  readonly operatorCount: number;

  /** Count of `TypedSsaFunction`s in `PlanBundle.functions`. */
  readonly functionCount: number;

  /** Count of `UiSurfaceManifest`s in `PlanBundle.surfaces`. */
  readonly surfaceCount: number;

  /** Count of unlowered `LegacyCompartmentNode`s (`0` for pure `.wasm`). */
  readonly legacyNodeCount: number;
}

/** Process V8 heap, WebAssembly memory, and SQLite WAL disk metrics. */
export interface DemoRuntimeMetrics {
  /** V8 JS heap bytes currently in use. */
  readonly v8HeapUsedBytes: number;

  /** V8 JS total allocated heap bytes. */
  readonly v8HeapTotalBytes: number;

  /** Process resident set size in bytes. */
  readonly rssBytes: number;

  /** V8 external C++/buffer memory in bytes. */
  readonly externalBytes: number;

  /** Shared `.wasm` module binary size in bytes. */
  readonly wasmBinaryBytes: number;

  /** Current `.wasm` linear memory size in bytes. */
  readonly wasmLinearMemoryBytes: number;

  /** Growth in `.wasm` linear memory since initialization in bytes. */
  readonly wasmLinearMemoryGrowthBytes: number;

  /** Total on-disk SQLite database + `-wal` + `-shm` bytes across spaces. */
  readonly sqliteDiskBytes: number;

  /** Active connected WebSocket client count. */
  readonly wsClients: number;
}

/** Telemetry recorded for the most recent surface evaluation or handler turn. */
export interface DemoLastOpTelemetry {
  /** Operation label (for example `"handler:alpha/save"`). */
  readonly opName: string;

  /** Target space identifier. */
  readonly spaceId: string;

  /** Safe-Rust `.wasm` execution duration in microseconds. */
  readonly wasmExecUs: number;

  /** Durable SQLite WAL commit duration in milliseconds. */
  readonly walCommitMs: number;

  /** Declarative surface and IVM evaluation duration in milliseconds. */
  readonly surfaceEvalMs: number;

  /** Deterministic SSA instruction fuel consumed. */
  readonly fuelUsed: number;

  /** Simulated WAN round-trip latency setting in milliseconds. */
  readonly simulatedRttMs: number;

  /** End-to-end latency including simulated WAN RTT in milliseconds. */
  readonly simulatedE2eMs: number;

  /** Deterministic work counters accumulated during the operation. */
  readonly counters: WorkCounters;
}

/** Startup seeding hook invoked when mounted SQLite stores are empty. */
export type DemoSeedFn = (
  host: SpaceHost,
  options: DemoAppOptions,
) => Promise<void> | void;

/** Configuration options accepted by `CompiledRuntimeDemoApp.create()`. */
export interface DemoAppOptions extends DemoSeedOptions {
  /** Optional directory for SQLite stores; uses a fresh temp dir if omitted. */
  readonly tempDir?: string;

  /** Mounted pattern space configurations (`DEMO_PATTERN_SPACES` by default). */
  readonly spaces?: readonly DemoSpaceMountConfig[];

  /** Registered viewer identities (`DEMO_IDENTITIES` by default). */
  readonly identities?: readonly DemoIdentityConfig[];

  /** Optional startup seeding callback (`seedDefaultDemoSpaces` by default). */
  readonly seedFn?: DemoSeedFn | null;
}

/** Options accepted by `startDemoServer()`. */
export interface DemoServerOptions extends DemoAppOptions {
  /** Listening hostname (defaults to `127.0.0.1`). */
  readonly hostname?: string;

  /** Listening port (defaults to `8788`). */
  readonly port?: number;
}

/**
 * Minimal WebSocket-compatible push channel accepted by
 * `CompiledRuntimeDemoApp.attachSocket()`.
 */
export interface DemoSocket {
  /** Current WebSocket readiness state (`1` when open). */
  readonly readyState: number;

  /** Transmits a UTF-8 JSON frame to the connected client. */
  send(data: string): void;

  /** Closes the WebSocket channel. */
  close(): void;

  /** Registers lifecycle event listeners on the socket. */
  addEventListener(
    type: "open" | "close" | "error",
    listener: (event: Event) => void,
  ): void;

  /** Registers incoming frame listeners on the socket. */
  addEventListener(
    type: "message",
    listener: (event: MessageEvent) => void,
  ): void;
}

interface SocketSubscription {
  readonly spaceId: string;
  readonly surfaceId?: string;
  readonly viewerDid: string;
  readonly tz: string;
  readonly rowMode: RowMode;
  readonly rttMs: number;
  readonly uiState: Readonly<Record<string, string>>;
}

interface StoredSpaceSource {
  readonly patternFile: string;
  readonly sourceText: string;
}

/**
 * Serializes `payload` to JSON, converting safe-integer `bigint` values to JSON
 * numbers so numeric client predicates (`gt`, `gte`, `eq`) work natively after
 * `JSON.parse()`, and out-of-range `bigint` values to decimal strings.
 */
function stringifyJson(payload: unknown): string {
  return JSON.stringify(payload, (_key, value: unknown) => {
    if (typeof value === "bigint") {
      const asNumber = Number(value);
      return Number.isSafeInteger(asNumber) ? asNumber : String(value);
    }
    if (value instanceof Uint8Array) {
      return Array.from(value);
    }
    return value;
  });
}

/** Builds a UTF-8 `application/json` `Response` with `status`. */
function jsonResponse(payload: unknown, status = 200): Response {
  return new Response(stringifyJson(payload), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

/** Parses an incoming HTTP request body as a non-array JSON object. */
async function parseJsonObject(
  request: Request,
): Promise<Record<string, unknown>> {
  const raw: unknown = await request.json();
  if (!isObjectNotArray(raw)) {
    throw new Error("Expected JSON object request body");
  }
  return raw;
}

/** Reads an optional string property from `obj`. */
function readOptStr(
  obj: Record<string, unknown>,
  key: string,
): string | undefined {
  const val = obj[key];
  return typeof val === "string" && val.length > 0 ? val : undefined;
}

/** Reads a string property from `obj` with `fallback`. */
function readStr(
  obj: Record<string, unknown>,
  key: string,
  fallback = "",
): string {
  const val = obj[key];
  return typeof val === "string" ? val : fallback;
}

/** Sanitizes a logical `spaceId` into a safe single-segment filename stem. */
function sanitizeFileSegment(raw: string): string {
  const cleaned = raw.replace(/[^A-Za-z0-9._-]/g, "_");
  return cleaned.length > 0 ? cleaned : "space";
}

/** Resolves a pattern source path against `PACKAGE_ROOT` when relative. */
function resolvePatternFilePath(patternFile: string): string {
  return isAbsolute(patternFile)
    ? patternFile
    : join(PACKAGE_ROOT, patternFile);
}

/** Clamps simulated WAN RTT milliseconds to `[0, 500]`. */
function clampRttMs(val: unknown): number {
  const num = typeof val === "number"
    ? val
    : typeof val === "string" && val.trim().length > 0
    ? Number(val)
    : 0;
  if (!Number.isFinite(num)) {
    return 0;
  }
  return Math.max(0, Math.min(500, num));
}

/** Normalizes CFC §8.17 `rowMode` to `"cleared"` or `"fail"`. */
function parseRowMode(val: unknown): RowMode {
  return val === "cleared" ? "cleared" : "fail";
}

/** Validates an IANA `timeZone` identifier, falling back to `"UTC"`. */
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

/** Coerces a JSON object into a `Record<string, string>` UI state map. */
function parseUiStateRecord(raw: unknown): Readonly<Record<string, string>> {
  if (raw === undefined || raw === null) {
    return {};
  }
  if (!isObjectNotArray(raw)) {
    throw new Error("Expected uiState to be a JSON object");
  }
  const out: Record<string, string> = {};
  for (const [key, val] of Object.entries(raw)) {
    if (val === null || val === undefined) {
      out[key] = "";
    } else if (
      typeof val === "string" ||
      typeof val === "number" ||
      typeof val === "boolean" ||
      typeof val === "bigint"
    ) {
      out[key] = String(val);
    } else {
      throw new Error(`Invalid non-scalar uiState value for key ${key}`);
    }
  }
  return out;
}

/** Parses an optional `?uiState=<json>` query parameter string. */
function parseUiStateQueryParam(
  rawParam: string | null,
): Readonly<Record<string, string>> | undefined {
  if (rawParam === null || rawParam.trim().length === 0) {
    return undefined;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawParam);
  } catch {
    throw new Error("Malformed JSON in uiState query parameter");
  }
  return parseUiStateRecord(parsed);
}

/** Converts an untrusted JSON value into a validated `ScalarValue`. */
function parseScalarValue(raw: unknown, label: string): ScalarValue {
  if (
    raw === null ||
    typeof raw === "boolean" ||
    typeof raw === "number" ||
    typeof raw === "bigint" ||
    typeof raw === "string"
  ) {
    return raw;
  }
  if (raw instanceof Uint8Array) {
    return raw;
  }
  if (isCapabilityRef(raw)) {
    return raw;
  }
  if (Array.isArray(raw)) {
    return raw.map((item, idx) => parseScalarValue(item, `${label}[${idx}]`));
  }
  if (isObjectNotArray(raw)) {
    const out: Record<string, ScalarValue> = {};
    for (const [k, v] of Object.entries(raw)) {
      if (v !== undefined) {
        out[k] = parseScalarValue(v, `${label}.${k}`);
      }
    }
    return out;
  }
  throw new Error(`Unsupported argument value at ${label}`);
}

/** Parses an untrusted JSON object into a `Record<string, ScalarValue>`. */
function parseScalarRecord(
  raw: unknown,
  label = "args",
): Readonly<Record<string, ScalarValue>> {
  if (raw === undefined || raw === null) {
    return {};
  }
  if (!isObjectNotArray(raw)) {
    throw new Error(`Expected ${label} to be a JSON object`);
  }
  const out: Record<string, ScalarValue> = {};
  for (const [key, val] of Object.entries(raw)) {
    if (val !== undefined) {
      out[key] = parseScalarValue(val, `${label}.${key}`);
    }
  }
  return out;
}

/** Parses an optional JSON query parameter into a `Record<string, ScalarValue>`. */
function parseScalarRecordQueryParam(
  rawParam: string | null,
  paramName: string,
): Readonly<Record<string, ScalarValue>> | undefined {
  if (rawParam === null || rawParam.trim().length === 0) {
    return undefined;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawParam);
  } catch {
    throw new Error(`Malformed JSON in ${paramName} query parameter`);
  }
  return parseScalarRecord(parsed, paramName);
}

/** Parses an optional `?viewParams=<json>` query parameter map. */
function parseViewParamsQueryParam(
  rawParam: string | null,
):
  | Readonly<Record<string, Readonly<Record<string, ScalarValue>>>>
  | undefined {
  if (rawParam === null || rawParam.trim().length === 0) {
    return undefined;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawParam);
  } catch {
    throw new Error("Malformed JSON in viewParams query parameter");
  }
  if (!isObjectNotArray(parsed)) {
    throw new Error("Expected viewParams to be a JSON object");
  }
  const out: Record<string, Readonly<Record<string, ScalarValue>>> = {};
  for (const [viewName, viewMap] of Object.entries(parsed)) {
    out[viewName] = parseScalarRecord(viewMap, `viewParams.${viewName}`);
  }
  return out;
}

/** Validates an optional `TrustedGestureOverride` payload on handler dispatch. */
function parseGestureOverride(
  raw: unknown,
): TrustedGestureOverride | undefined {
  if (raw === undefined || raw === null) {
    return undefined;
  }
  if (!isObjectNotArray(raw)) {
    throw new Error("Expected gestureOverride to be a JSON object");
  }
  const surfaceId = readOptStr(raw, "surfaceId");
  const actionId = readOptStr(raw, "actionId");
  const planHash = readOptStr(raw, "planHash");
  const gestureNonce = readOptStr(raw, "gestureNonce");
  const sourceState = raw.sourceState === "confirmed" ||
      raw.sourceState === "optimistic"
    ? raw.sourceState
    : undefined;
  const guardScope = raw.guardScope === "space" ||
      raw.guardScope === "user" ||
      raw.guardScope === "session"
    ? raw.guardScope
    : undefined;
  const containsIframe = typeof raw.containsIframe === "boolean"
    ? raw.containsIframe
    : undefined;
  const renderSeq = typeof raw.renderSeq === "number" &&
      Number.isFinite(raw.renderSeq)
    ? raw.renderSeq
    : undefined;
  const gestureTimeSec = typeof raw.gestureTimeSec === "number" &&
      Number.isFinite(raw.gestureTimeSec)
    ? raw.gestureTimeSec
    : undefined;
  const bypassTrustedSurface = typeof raw.bypassTrustedSurface === "boolean"
    ? raw.bypassTrustedSurface
    : undefined;

  let visualState: Partial<TrustedChromeVisualState> | undefined;
  if (isObjectNotArray(raw.visualState)) {
    const vs: Record<string, number | boolean> = {};
    for (const [k, v] of Object.entries(raw.visualState)) {
      if (typeof v === "number" || typeof v === "boolean") {
        vs[k] = v;
      }
    }
    visualState = vs as Partial<TrustedChromeVisualState>;
  }

  let disclosedSlots: readonly DisclosedSlotSnapshot[] | undefined;
  if (Array.isArray(raw.disclosedSlots)) {
    const slots: DisclosedSlotSnapshot[] = [];
    for (const item of raw.disclosedSlots) {
      if (!isObjectNotArray(item) || !isObjectNotArray(item.target)) {
        continue;
      }
      const t = item.target;
      const role: TrustedSlotRole = t.slotRole === "bound-arg" ||
          t.slotRole === "authorship" ||
          t.slotRole === "picker-option"
        ? t.slotRole
        : "disclosed";
      if (
        typeof t.relationId === "number" &&
        typeof t.primaryKey === "string" &&
        typeof t.slotId === "number" &&
        typeof item.confId === "number" &&
        typeof item.integId === "number"
      ) {
        const userPartitionDid = readOptStr(t, "userPartitionDid");
        const issuerDid = readOptStr(item, "issuerDid");
        const writerPlanHash = readOptStr(item, "writerPlanHash");
        slots.push({
          target: {
            relationId: t.relationId,
            primaryKey: t.primaryKey,
            slotId: t.slotId,
            slotRole: role,
            ...(userPartitionDid !== undefined ? { userPartitionDid } : {}),
          },
          value: parseScalarValue(item.value ?? null, "disclosedSlots.value"),
          confId: item.confId,
          integId: item.integId,
          ...(issuerDid !== undefined ? { issuerDid } : {}),
          ...(writerPlanHash !== undefined ? { writerPlanHash } : {}),
        });
      }
    }
    disclosedSlots = slots;
  }

  return {
    ...(surfaceId !== undefined ? { surfaceId } : {}),
    ...(actionId !== undefined ? { actionId } : {}),
    ...(planHash !== undefined ? { planHash } : {}),
    ...(sourceState !== undefined ? { sourceState } : {}),
    ...(guardScope !== undefined ? { guardScope } : {}),
    ...(containsIframe !== undefined ? { containsIframe } : {}),
    ...(visualState !== undefined ? { visualState } : {}),
    ...(gestureNonce !== undefined ? { gestureNonce } : {}),
    ...(renderSeq !== undefined ? { renderSeq } : {}),
    ...(gestureTimeSec !== undefined ? { gestureTimeSec } : {}),
    ...(disclosedSlots !== undefined ? { disclosedSlots } : {}),
    ...(bypassTrustedSurface !== undefined ? { bypassTrustedSurface } : {}),
  };
}

/**
 * Pattern-agnostic multi-space HTTP and WebSocket demo host backed by
 * `SpaceHost`, on-disk SQLite WAL `TupleStore`s, and `WasmCoreEngine`.
 */
export class CompiledRuntimeDemoApp {
  readonly #tempDir: string;
  readonly #ownsTempDir: boolean;
  readonly #dbPaths: readonly string[];
  readonly #host: SpaceHost;
  readonly #identities: readonly DemoIdentityConfig[];
  readonly #compilationStats: readonly SpaceCompilationStat[];
  readonly #spaceSources: ReadonlyMap<string, StoredSpaceSource>;
  readonly #wasmBytes: number;
  readonly #wasmLinearMemoryInitBytes: number;
  readonly #wsClients = new Map<DemoSocket, SocketSubscription>();

  #lastOp: DemoLastOpTelemetry;
  #closed = false;

  /**
   * Constructs an instance from pre-initialized `SpaceHost` state. Prefer
   * `CompiledRuntimeDemoApp.create()` to compile, mount, and seed spaces.
   */
  constructor(init: {
    readonly tempDir: string;
    readonly ownsTempDir: boolean;
    readonly dbPaths: readonly string[];
    readonly host: SpaceHost;
    readonly identities: readonly DemoIdentityConfig[];
    readonly compilationStats: readonly SpaceCompilationStat[];
    readonly spaceSources: ReadonlyMap<string, StoredSpaceSource>;
    readonly wasmBytes: number;
    readonly wasmLinearMemoryInitBytes: number;
  }) {
    this.#tempDir = init.tempDir;
    this.#ownsTempDir = init.ownsTempDir;
    this.#dbPaths = init.dbPaths;
    this.#host = init.host;
    this.#identities = init.identities;
    this.#compilationStats = init.compilationStats;
    this.#spaceSources = init.spaceSources;
    this.#wasmBytes = init.wasmBytes;
    this.#wasmLinearMemoryInitBytes = init.wasmLinearMemoryInitBytes;
    this.#lastOp = {
      opName: "boot",
      spaceId: init.compilationStats[0]?.spaceId ?? "",
      wasmExecUs: 0,
      walCommitMs: 0,
      surfaceEvalMs: 0,
      fuelUsed: 0,
      simulatedRttMs: 0,
      simulatedE2eMs: 0,
      counters: createWorkCounters(),
    };
  }

  //
  // Instance members
  //

  /** Underlying `SpaceHost` coordinating all mounted `PlanBundle` spaces. */
  get host(): SpaceHost {
    return this.#host;
  }

  /** Directory holding the on-disk SQLite WAL databases. */
  get tempDir(): string {
    return this.#tempDir;
  }

  /** Active connected WebSocket client count. */
  get webSocketClientCount(): number {
    return this.#wsClients.size;
  }

  /** Configured viewer identities registered in this host. */
  get identities(): readonly DemoIdentityConfig[] {
    return this.#identities;
  }

  /** Per-space ahead-of-time compilation and `.wasm` verification statistics. */
  get compilationStats(): readonly SpaceCompilationStat[] {
    return this.#compilationStats;
  }

  /**
   * Attaches a WebSocket-compatible push channel to receive live surface
   * snapshots without requiring a network HTTP upgrade socket.
   */
  attachSocket(
    socket: DemoSocket,
    query: Record<string, unknown> = {},
  ): void {
    const initialSub = this.#subscriptionFromRecord(query, undefined);
    this.#attachWebSocket(socket, initialSub);
  }

  /**
   * Dispatches an incoming HTTP or WebSocket upgrade `Request` against
   * `SpaceHost` without requiring network sockets.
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

      if (method === "GET" && path === "/assets/cf-ui.js") {
        const bundleBytes = await getCfUiBrowserBundle();
        return new Response(bundleBytes, {
          status: 200,
          headers: {
            "content-type": "application/javascript; charset=utf-8",
            "cache-control": "no-store",
          },
        });
      }

      if (
        method === "GET" &&
        (path === "/explainer" ||
          path === "/compiled-relational-runtime-explainer.html")
      ) {
        const html = await Deno.readTextFile(EXPLAINER_PATH);
        return new Response(html, {
          status: 200,
          headers: { "content-type": "text/html; charset=utf-8" },
        });
      }

      if (
        method === "GET" &&
        (path === "/explainer-10481" ||
          path === "/explainer-10531" ||
          path === "/explainer-new-spec" ||
          path === "/docs/specs/compiled-row-runtime/explainer.html" ||
          path === "/compiled-row-runtime-10481-explainer.html")
      ) {
        const html = await Deno.readTextFile(EXPLAINER_10481_PATH);
        return new Response(html, {
          status: 200,
          headers: { "content-type": "text/html; charset=utf-8" },
        });
      }

      if (
        method === "GET" &&
        path.endsWith(".md") &&
        !path.includes("..") &&
        /^\/(?:docs\/[A-Za-z0-9._/-]+|(?:README|\d{2}-[A-Za-z0-9._-]+))\.md$/
          .test(path)
      ) {
        const repoDocPath = path.startsWith("/docs/")
          ? path.slice(1)
          : `docs/specs/compiled-row-runtime/${path.slice(1)}`;
        return Response.redirect(
          `https://github.com/commonfabric/labs/blob/claude/compiled-row-runtime-explainer/${repoDocPath}`,
          302,
        );
      }

      if (method === "GET" && path === "/ws") {
        const upgrade = request.headers.get("upgrade");
        if (upgrade === null || upgrade.toLowerCase() !== "websocket") {
          return new Response("Upgrade: websocket required", { status: 426 });
        }
        const { socket, response } = Deno.upgradeWebSocket(request);
        this.#attachWebSocket(socket, this.#subscriptionFromUrl(url));
        return response;
      }

      if (method === "GET" && path === "/api/bootstrap") {
        return jsonResponse({
          ok: true,
          identities: this.#identities,
          spaces: this.#host.listSpaces(),
          compilationStats: this.#compilationStats,
          runtimeMetrics: this.#collectRuntimeMetrics(),
          lastOp: this.#lastOp,
        });
      }

      const bundleMatch = method === "GET" ? BUNDLE_ROUTE_RE.exec(path) : null;
      if (bundleMatch !== null) {
        const spaceId = decodeURIComponent(bundleMatch[1]);
        if (!this.#host.hasSpace(spaceId)) {
          return jsonResponse(
            { ok: false, error: `Unknown spaceId: ${spaceId}` },
            404,
          );
        }
        const runtime = this.#host.getSpace(spaceId);
        const sourceInfo = this.#spaceSources.get(spaceId);
        return jsonResponse({
          ok: true,
          spaceId,
          patternFile: sourceInfo?.patternFile ?? runtime.bundle.patternName,
          sourceText: sourceInfo?.sourceText ?? "",
          bundle: runtime.bundle,
        });
      }

      const surfaceMatch = method === "GET"
        ? SURFACE_ROUTE_RE.exec(path)
        : null;
      if (surfaceMatch !== null) {
        const spaceId = decodeURIComponent(surfaceMatch[1]);
        if (!this.#host.hasSpace(spaceId)) {
          return jsonResponse(
            { ok: false, error: `Unknown spaceId: ${spaceId}` },
            404,
          );
        }
        return jsonResponse(this.#handleGetSurface(spaceId, url));
      }

      const viewMatch = method === "GET" ? VIEW_ROUTE_RE.exec(path) : null;
      if (viewMatch !== null) {
        const spaceId = decodeURIComponent(viewMatch[1]);
        const viewName = decodeURIComponent(viewMatch[2]);
        if (!this.#host.hasSpace(spaceId)) {
          return jsonResponse(
            { ok: false, error: `Unknown spaceId: ${spaceId}` },
            404,
          );
        }
        return jsonResponse(this.#handleGetView(spaceId, viewName, url));
      }

      if (method === "POST" && path === "/api/compile") {
        const body = await parseJsonObject(request);
        return jsonResponse(this.#handleCompile(body));
      }

      const handlerMatch = method === "POST"
        ? HANDLER_ROUTE_RE.exec(path)
        : null;
      if (handlerMatch !== null) {
        const spaceId = decodeURIComponent(handlerMatch[1]);
        const handlerName = decodeURIComponent(handlerMatch[2]);
        if (!this.#host.hasSpace(spaceId)) {
          return jsonResponse(
            { ok: false, error: `Unknown spaceId: ${spaceId}` },
            404,
          );
        }
        const body = await parseJsonObject(request);
        return jsonResponse(
          this.#handlePostHandler(spaceId, handlerName, body),
        );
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

  /** Closes all WebSocket channels, SQLite stores, and owned temporary files. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const ws of this.#wsClients.keys()) {
      try {
        ws.close();
      } catch {
        // Ignore already-closed sockets during shutdown.
      }
    }
    this.#wsClients.clear();
    this.#host.close();
    if (this.#ownsTempDir) {
      try {
        Deno.removeSync(this.#tempDir, { recursive: true });
      } catch {
        // Ignore transient OS file-handle cleanup delays.
      }
    }
  }

  /** Resolves a viewer key or DID string to an authenticated principal DID. */
  #resolvePrincipalDid(raw: unknown): string {
    if (typeof raw === "string") {
      const trimmed = raw.trim();
      if (trimmed.length > 0) {
        const byDid = this.#identities.find((id) => id.did === trimmed);
        if (byDid !== undefined) {
          return byDid.did;
        }
        const byKey = this.#identities.find((id) => id.key === trimmed);
        if (byKey !== undefined) {
          return byKey.did;
        }
        if (trimmed.startsWith("did:")) {
          return trimmed;
        }
      }
    }
    return this.#identities[0]?.did ?? "did:key:anonymous";
  }

  /** Returns the default mounted `spaceId`, or `""` when none are mounted. */
  #defaultSpaceId(): string {
    return this.#host.listSpaces()[0]?.spaceId ?? "";
  }

  /** Evaluates `GET /api/spaces/:spaceId/surface`. */
  #handleGetSurface(spaceId: string, url: URL): Record<string, unknown> {
    const surfaceId = url.searchParams.get("surfaceId") ?? undefined;
    const viewerDid = this.#resolvePrincipalDid(
      url.searchParams.get("viewerDid") ?? url.searchParams.get("viewer"),
    );
    const tz = parseTimeZone(
      url.searchParams.get("tz") ?? url.searchParams.get("timeZone"),
    );
    const rowMode = parseRowMode(url.searchParams.get("rowMode"));
    const rttMs = clampRttMs(url.searchParams.get("rttMs"));
    const uiState = parseUiStateQueryParam(url.searchParams.get("uiState"));
    const viewParams = parseViewParamsQueryParam(
      url.searchParams.get("viewParams"),
    );

    const snapshot = this.#host.evaluateSurface(spaceId, {
      ...(surfaceId !== undefined && surfaceId.length > 0 ? { surfaceId } : {}),
      viewerDid,
      timeZone: tz,
      rowMode,
      ...(uiState !== undefined ? { uiState } : {}),
      ...(viewParams !== undefined ? { viewParams } : {}),
    });

    this.#lastOp = {
      opName: `surface:${spaceId}`,
      spaceId,
      wasmExecUs: 0,
      walCommitMs: 0,
      surfaceEvalMs: snapshot.evalMs,
      fuelUsed: 0,
      simulatedRttMs: rttMs,
      simulatedE2eMs: rttMs + snapshot.evalMs,
      counters: snapshot.counters,
    };

    return {
      ok: true,
      snapshot,
      runtimeMetrics: this.#collectRuntimeMetrics(),
      lastOp: this.#lastOp,
    };
  }

  /** Evaluates `GET /api/spaces/:spaceId/views/:viewName`. */
  #handleGetView(
    spaceId: string,
    viewName: string,
    url: URL,
  ): Record<string, unknown> {
    const viewerDid = this.#resolvePrincipalDid(
      url.searchParams.get("viewerDid") ?? url.searchParams.get("viewer"),
    );
    const tz = parseTimeZone(
      url.searchParams.get("tz") ?? url.searchParams.get("timeZone"),
    );
    const rowMode = parseRowMode(url.searchParams.get("rowMode"));
    const lookupKey = url.searchParams.get("lookupKey") ?? undefined;
    const params = parseScalarRecordQueryParam(
      url.searchParams.get("params"),
      "params",
    );

    const result = this.#host.queryView(spaceId, viewName, {
      viewerDid,
      timeZone: tz,
      rowMode,
      ...(lookupKey !== undefined && lookupKey.length > 0 ? { lookupKey } : {}),
      ...(params !== undefined ? { params } : {}),
    });

    return {
      ok: true,
      result,
      runtimeMetrics: this.#collectRuntimeMetrics(),
    };
  }

  /** Executes `POST /api/spaces/:spaceId/handlers/:handlerName`. */
  #handlePostHandler(
    spaceId: string,
    handlerName: string,
    body: Record<string, unknown>,
  ): {
    readonly ok: true;
    readonly dispatch: DispatchHandlerResult;
    readonly snapshot: EvaluatedSurfaceSnapshot;
    readonly runtimeMetrics: DemoRuntimeMetrics;
    readonly lastOp: DemoLastOpTelemetry;
  } {
    const callerDid = this.#resolvePrincipalDid(
      body.callerDid ?? body.viewerDid ?? body.viewer,
    );
    const args = parseScalarRecord(body.args, "args");
    const uiState = body.uiState !== undefined
      ? parseUiStateRecord(body.uiState)
      : undefined;
    const surfaceId = readOptStr(body, "surfaceId");
    const tz = parseTimeZone(body.tz ?? body.timeZone);
    const rowMode = parseRowMode(body.rowMode);
    const rttMs = clampRttMs(body.rttMs);
    const gestureOverride = parseGestureOverride(body.gestureOverride);

    const dispatchResult = this.#host.dispatchHandler(spaceId, handlerName, {
      callerDid,
      timeZone: tz,
      args,
      ...(gestureOverride !== undefined ? { gestureOverride } : {}),
    });

    const snapshot = this.#host.evaluateSurface(spaceId, {
      ...(surfaceId !== undefined ? { surfaceId } : {}),
      viewerDid: callerDid,
      timeZone: tz,
      rowMode,
      ...(uiState !== undefined ? { uiState } : {}),
    });

    const eventName = `handler:${spaceId}/${handlerName}`;
    const turnMs = dispatchResult.wasmExecUs / 1000 +
      dispatchResult.walCommitMs;
    this.#lastOp = {
      opName: eventName,
      spaceId,
      wasmExecUs: dispatchResult.wasmExecUs,
      walCommitMs: dispatchResult.walCommitMs,
      surfaceEvalMs: snapshot.evalMs,
      fuelUsed: dispatchResult.fuelUsed,
      simulatedRttMs: rttMs,
      simulatedE2eMs: rttMs + turnMs + snapshot.evalMs,
      counters: dispatchResult.counters,
    };

    const runtimeMetrics = this.#collectRuntimeMetrics();
    this.#broadcastSpaceSurface(spaceId, eventName, runtimeMetrics);

    return {
      ok: true,
      dispatch: dispatchResult,
      snapshot,
      runtimeMetrics,
      lastOp: this.#lastOp,
    };
  }

  /** Executes `POST /api/compile` for live `.tsx` pattern inspection. */
  #handleCompile(body: Record<string, unknown>): Record<string, unknown> {
    const sourceText = readStr(body, "sourceText");
    if (sourceText.trim().length === 0) {
      throw new Error("sourceText must be non-empty");
    }
    const rawPatternName = readStr(body, "patternName").trim();
    const file = readStr(body, "file").trim() ||
      `patterns/${rawPatternName || "live-inspector"}.tsx`;

    const tCompile0 = performance.now();
    const bundle = compilePatternSource({
      file,
      sourceText,
      ...(rawPatternName.length > 0 ? { patternName: rawPatternName } : {}),
    });
    const compileMs = performance.now() - tCompile0;

    const tVerify0 = performance.now();
    const verifications = bundle.functions.map((fn) => {
      const res = this.#host.wasmEngine.verifyFunction(fn);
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

  /** Builds a `SocketSubscription` from URL search parameters on `/ws`. */
  #subscriptionFromUrl(url: URL): SocketSubscription {
    const requestedSpace = url.searchParams.get("spaceId");
    const spaceId = requestedSpace !== null &&
        this.#host.hasSpace(requestedSpace)
      ? requestedSpace
      : this.#defaultSpaceId();
    const surfaceId = url.searchParams.get("surfaceId") ?? undefined;
    const uiState = parseUiStateQueryParam(url.searchParams.get("uiState")) ??
      {};
    return {
      spaceId,
      ...(surfaceId !== undefined && surfaceId.length > 0 ? { surfaceId } : {}),
      viewerDid: this.#resolvePrincipalDid(
        url.searchParams.get("viewerDid") ?? url.searchParams.get("viewer"),
      ),
      tz: parseTimeZone(
        url.searchParams.get("tz") ?? url.searchParams.get("timeZone"),
      ),
      rowMode: parseRowMode(url.searchParams.get("rowMode")),
      rttMs: clampRttMs(url.searchParams.get("rttMs")),
      uiState,
    };
  }

  /** Merges an incoming JSON record over `prev` to form a `SocketSubscription`. */
  #subscriptionFromRecord(
    record: Record<string, unknown>,
    prev: SocketSubscription | undefined,
  ): SocketSubscription {
    const rawSpace = readOptStr(record, "spaceId");
    const spaceId = rawSpace !== undefined && this.#host.hasSpace(rawSpace)
      ? rawSpace
      : (prev?.spaceId ?? this.#defaultSpaceId());
    const rawSurface = readOptStr(record, "surfaceId");
    const surfaceId = rawSurface ?? prev?.surfaceId;

    const hasViewer = record.viewerDid !== undefined ||
      record.viewer !== undefined;
    const viewerDid = hasViewer
      ? this.#resolvePrincipalDid(record.viewerDid ?? record.viewer)
      : (prev?.viewerDid ?? this.#resolvePrincipalDid(undefined));

    const hasTz = record.tz !== undefined || record.timeZone !== undefined;
    const tz = hasTz
      ? parseTimeZone(record.tz ?? record.timeZone)
      : (prev?.tz ?? "UTC");

    const rowMode = record.rowMode !== undefined
      ? parseRowMode(record.rowMode)
      : (prev?.rowMode ?? "fail");

    const rttMs = record.rttMs !== undefined
      ? clampRttMs(record.rttMs)
      : (prev?.rttMs ?? 0);

    let uiState: Readonly<Record<string, string>> = prev?.uiState ?? {};
    if (record.uiState !== undefined) {
      if (typeof record.uiState === "string") {
        uiState = parseUiStateQueryParam(record.uiState) ?? {};
      } else {
        uiState = parseUiStateRecord(record.uiState);
      }
    } else if (prev !== undefined && prev.spaceId !== spaceId) {
      uiState = {};
    }

    return {
      spaceId,
      ...(surfaceId !== undefined && surfaceId.length > 0 ? { surfaceId } : {}),
      viewerDid,
      tz,
      rowMode,
      rttMs,
      uiState,
    };
  }

  /** Wires lifecycle and `subscribe` listeners onto `socket`. */
  #attachWebSocket(socket: DemoSocket, initialSub: SocketSubscription): void {
    this.#wsClients.set(socket, initialSub);

    const pushCurrentSnapshot = (eventLabel: string): void => {
      if (socket.readyState !== WebSocket.OPEN) {
        return;
      }
      const sub = this.#wsClients.get(socket);
      if (sub === undefined || !this.#host.hasSpace(sub.spaceId)) {
        return;
      }
      try {
        const snapshot = this.#host.evaluateSurface(sub.spaceId, {
          ...(sub.surfaceId !== undefined ? { surfaceId: sub.surfaceId } : {}),
          viewerDid: sub.viewerDid,
          timeZone: sub.tz,
          rowMode: sub.rowMode,
          uiState: sub.uiState,
        });
        const runtimeMetrics = this.#collectRuntimeMetrics();
        socket.send(
          stringifyJson({
            type: "surface",
            event: eventLabel,
            spaceId: sub.spaceId,
            payload: {
              ok: true,
              spaceId: sub.spaceId,
              viewerDid: sub.viewerDid,
              tz: sub.tz,
              rowMode: sub.rowMode,
              snapshot,
              runtimeMetrics,
              lastOp: this.#lastOp,
            },
          }),
        );
      } catch {
        // Ignore transient push failures on closing sockets.
      }
    };

    socket.addEventListener("open", () => {
      pushCurrentSnapshot("connected");
    });

    socket.addEventListener("message", (event: MessageEvent) => {
      if (typeof event.data !== "string") return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(event.data);
      } catch {
        return;
      }
      if (!isObjectNotArray(parsed) || parsed.type !== "subscribe") {
        return;
      }
      const prev = this.#wsClients.get(socket);
      const nextSub = this.#subscriptionFromRecord(parsed, prev);
      this.#wsClients.set(socket, nextSub);
      pushCurrentSnapshot("subscribed");
    });

    const cleanup = (): void => {
      this.#wsClients.delete(socket);
    };
    socket.addEventListener("close", cleanup);
    socket.addEventListener("error", cleanup);

    if (socket.readyState === WebSocket.OPEN) {
      pushCurrentSnapshot("connected");
    }
  }

  /**
   * Pushes viewer-isolated `EvaluatedSurfaceSnapshot` frames to all open
   * WebSocket clients subscribed to `spaceId`.
   */
  #broadcastSpaceSurface(
    spaceId: string,
    eventLabel: string,
    runtimeMetrics: DemoRuntimeMetrics,
  ): void {
    if (this.#wsClients.size === 0 || !this.#host.hasSpace(spaceId)) {
      return;
    }

    const cache = new Map<string, EvaluatedSurfaceSnapshot>();
    for (const [socket, sub] of this.#wsClients.entries()) {
      if (socket.readyState !== WebSocket.OPEN || sub.spaceId !== spaceId) {
        continue;
      }
      const cacheKey = JSON.stringify([
        sub.viewerDid,
        sub.surfaceId ?? "",
        sub.tz,
        sub.rowMode,
        sub.uiState,
      ]);
      let snapshot = cache.get(cacheKey);
      if (snapshot === undefined) {
        try {
          snapshot = this.#host.evaluateSurface(spaceId, {
            ...(sub.surfaceId !== undefined
              ? { surfaceId: sub.surfaceId }
              : {}),
            viewerDid: sub.viewerDid,
            timeZone: sub.tz,
            rowMode: sub.rowMode,
            uiState: sub.uiState,
          });
          cache.set(cacheKey, snapshot);
        } catch {
          continue;
        }
      }

      try {
        socket.send(
          stringifyJson({
            type: "surface",
            event: eventLabel,
            spaceId,
            payload: {
              ok: true,
              spaceId,
              viewerDid: sub.viewerDid,
              tz: sub.tz,
              rowMode: sub.rowMode,
              snapshot,
              runtimeMetrics,
              lastOp: this.#lastOp,
            },
          }),
        );
      } catch {
        this.#wsClients.delete(socket);
      }
    }
  }

  /** Collects live V8, `.wasm`, and on-disk SQLite WAL telemetry. */
  #collectRuntimeMetrics(): DemoRuntimeMetrics {
    const mem = Deno.memoryUsage();
    const wasmMem = this.#host.wasmEngine.memoryMetrics();
    return {
      v8HeapUsedBytes: mem.heapUsed,
      v8HeapTotalBytes: mem.heapTotal,
      rssBytes: mem.rss,
      externalBytes: mem.external,
      wasmBinaryBytes: wasmMem.moduleByteLength ?? this.#wasmBytes,
      wasmLinearMemoryBytes: wasmMem.linearMemoryByteLength,
      wasmLinearMemoryGrowthBytes: wasmMem.linearMemoryByteLength -
        this.#wasmLinearMemoryInitBytes,
      sqliteDiskBytes: this.#measureSqliteDiskBytes(),
      wsClients: this.#wsClients.size,
    };
  }

  /** Totals `.sqlite`, `.sqlite-wal`, and `.sqlite-shm` bytes across spaces. */
  #measureSqliteDiskBytes(): number {
    let total = 0;
    for (const base of this.#dbPaths) {
      for (const suffix of ["", "-wal", "-shm"]) {
        try {
          total += Deno.statSync(`${base}${suffix}`).size;
        } catch {
          // WAL or SHM sidecar file may not exist when checkpointed.
        }
      }
    }
    return total;
  }

  //
  // Static members
  //

  /**
   * Compiles, verifies, mounts, and optionally seeds all configured pattern
   * spaces inside `SpaceHost` backed by per-space SQLite WAL databases.
   */
  static async create(
    options: DemoAppOptions = {},
  ): Promise<CompiledRuntimeDemoApp> {
    const ownsTempDir = options.tempDir === undefined;
    const tempDir = options.tempDir ??
      Deno.makeTempDirSync({ prefix: "cf-compiled-demo-" });
    if (!ownsTempDir) {
      Deno.mkdirSync(tempDir, { recursive: true });
    }

    const host = await SpaceHost.create();
    const identities = options.identities ?? DEMO_IDENTITIES;
    for (const identity of identities) {
      host.setPrincipalClearance(identity.did, identity.clearanceAtoms);
    }

    const spaceConfigs = options.spaces ?? DEMO_PATTERN_SPACES;
    const dbPaths: string[] = [];
    const compilationStats: SpaceCompilationStat[] = [];
    const spaceSources = new Map<string, StoredSpaceSource>();

    try {
      for (const cfg of spaceConfigs) {
        const dbPath = join(
          tempDir,
          `${sanitizeFileSegment(cfg.spaceId)}.sqlite`,
        );
        dbPaths.push(dbPath);

        let bundle: PlanBundle;
        let compileMs = 0;
        let sourceBytes = 0;
        let patternFileLabel = cfg.patternFile ?? `${cfg.spaceId}.tsx`;

        if (cfg.bundle !== undefined) {
          bundle = cfg.bundle;
          patternFileLabel = cfg.patternFile ?? bundle.patternName;
          if (cfg.sourceText !== undefined) {
            sourceBytes = TEXT_ENCODER.encode(cfg.sourceText).byteLength;
            spaceSources.set(cfg.spaceId, {
              patternFile: patternFileLabel,
              sourceText: cfg.sourceText,
            });
          }
        } else {
          const sourceText = cfg.sourceText ??
            (cfg.patternFile !== undefined
              ? await Deno.readTextFile(resolvePatternFilePath(cfg.patternFile))
              : undefined);
          if (sourceText === undefined) {
            throw new Error(
              `Space ${cfg.spaceId} requires patternFile, sourceText, or bundle`,
            );
          }
          sourceBytes = TEXT_ENCODER.encode(sourceText).byteLength;
          const tCompile0 = performance.now();
          bundle = compilePatternSource({
            file: patternFileLabel,
            sourceText,
          });
          compileMs = performance.now() - tCompile0;
          spaceSources.set(cfg.spaceId, {
            patternFile: patternFileLabel,
            sourceText,
          });
        }

        const tVerify0 = performance.now();
        let allVerified = true;
        for (const fn of bundle.functions) {
          const res = host.wasmEngine.verifyFunction(fn);
          if (!res.ok) {
            allVerified = false;
          }
        }
        const wasmVerifyUs = (performance.now() - tVerify0) * 1000;

        await host.mountSpace({
          spaceId: cfg.spaceId,
          ...(cfg.spaceDid !== undefined ? { spaceDid: cfg.spaceDid } : {}),
          title: cfg.title,
          bundle,
          dbPath,
          ...(cfg.wishMap !== undefined ? { wishMap: cfg.wishMap } : {}),
        });

        compilationStats.push({
          spaceId: cfg.spaceId,
          title: cfg.title,
          patternName: bundle.patternName,
          patternFile: patternFileLabel,
          sourceBytes,
          planHash: bundle.planHash,
          compileMs,
          wasmVerifyUs,
          allFunctionsVerified: allVerified,
          relationCount: bundle.relations.length,
          operatorCount: bundle.operators.length,
          functionCount: bundle.functions.length,
          surfaceCount: bundle.surfaces.length,
          legacyNodeCount: bundle.legacyNodes.length,
        });
      }

      const anyFreshStore = host.listSpaces().some((s) => s.headSeq === 0);
      if (anyFreshStore && options.seedFn !== null) {
        const seedHook = options.seedFn ?? seedDefaultDemoSpaces;
        await seedHook(host, options);
      }

      let wasmBytes = 0;
      try {
        wasmBytes = (await Deno.stat(getCompiledRuntimeWasmPath())).size;
      } catch {
        // Fallback to moduleByteLength below if stat is unavailable.
      }
      const wasmMem = host.wasmEngine.memoryMetrics();

      return new CompiledRuntimeDemoApp({
        tempDir,
        ownsTempDir,
        dbPaths,
        host,
        identities,
        compilationStats,
        spaceSources,
        wasmBytes: wasmMem.moduleByteLength ?? wasmBytes,
        wasmLinearMemoryInitBytes: wasmMem.linearMemoryByteLength,
      });
    } catch (err) {
      host.close();
      if (ownsTempDir) {
        try {
          Deno.removeSync(tempDir, { recursive: true });
        } catch {
          // Ignore cleanup errors after startup failure.
        }
      }
      throw err;
    }
  }
}

/** Creates and initializes a `CompiledRuntimeDemoApp` instance. */
export async function createDemoApp(
  options: DemoAppOptions = {},
): Promise<CompiledRuntimeDemoApp> {
  return await CompiledRuntimeDemoApp.create(options);
}

/**
 * Starts the HTTP and WebSocket demo server bound to `hostname:port`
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
  const { app, server } = await startDemoServer({ preloadLocalSnapshot: true });
  let shuttingDown = false;
  const shutdown = (): void => {
    if (shuttingDown) return;
    shuttingDown = true;
    try {
      app.close();
    } finally {
      void server.shutdown().finally(() => Deno.exit(0));
    }
  };
  Deno.addSignalListener("SIGINT", shutdown);
  Deno.addSignalListener("SIGTERM", shutdown);
}
