/**
 * Server-driven cold-load delivery Modes A, B, and C (§5.1) plus CFC §17.1
 * session-bound capability handle tables (`SessionCapabilityTable`).
 */

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { ActorContext, SplitCfcEngine } from "../cfc/mod.ts";
import type {
  DemandIvmEngine,
  ViewOutputRow,
  ViewPullResult,
} from "../ivm/mod.ts";
import type {
  CapabilityRef,
  ConfClassId,
  ContentDigest,
  DemandState,
  IntegRecordId,
  PlanBundle,
  RowMode,
  ScalarValue,
  SeqNo,
  TupleStore,
  UiSurfaceManifest,
  WorkCounters,
} from "../types.ts";
import { isCapabilityRef } from "../vm/mod.ts";

import {
  CfcTrustedRenderProfile,
  SlotBindingHandle,
  type TrustedSinkClass,
} from "./slot-bridge.ts";

const TEXT_ENCODER = new TextEncoder();

/** Maximum wire bootstrap budget (`64 KiB`) for first-screen Mode A/B/C frames. */
export const MAX_FIRST_SCREEN_WIRE_BYTES = 65_536;

/** Maximum byte budget (`15 KiB`) for the Mode B pre-WASM client shim. */
export const MAX_MODE_B_SHIM_BYTES = 15_360;

/** Maximum byte budget (`5 KiB`) for the Mode C pre-hydration composer shim. */
export const MAX_MODE_C_COMPOSER_SHIM_BYTES = 5_120;

/**
 * Compact Mode B pre-WASM client bootstrap shim (`< 15 KB`) enabling
 * interactive slot binding and composer intent queuing before `.wasm` loads.
 */
export const MODE_B_CLIENT_SHIM_SOURCE =
  `(()=>{const q=[];globalThis.__cfModeB={enqueue:(t,a)=>q.push({text:String(t),actionToken:a,ts:Date.now()}),drain:()=>q.splice(0,q.length),size:()=>q.length};})();`;

/**
 * Minimal Mode C pre-hydration composer shim (`< 5 KB`) buffering composer
 * submits until client hydration adopts the DSD DOM tree.
 */
export const MODE_C_COMPOSER_SHIM_SOURCE =
  `(()=>{const q=[];globalThis.__cfModeC={queue:(t)=>q.push({text:String(t),ts:Date.now()}),take:()=>q.splice(0,q.length),len:()=>q.length};})();`;

/** Error thrown when a client event cites an unauthorized capability token. */
export class UnauthorizedCapabilityHandleError extends Error {
  /** Constructs an instance describing the unauthorized capability token. */
  constructor(message: string) {
    super(message);
    this.name = "UnauthorizedCapabilityHandleError";
  }
}

/** Opaque session-bound capability reference serialized onto the wire. */
export interface SessionWireHandle {
  /** Session-scoped handle token (`sh_1`, `sh_2`, ...). */
  readonly token: string;

  /** Narrowed capability right (`compare`, `read`, `write`, or `stream`). */
  readonly right: CapabilityRef["right"];

  /** Target space DID scoped to this session. */
  readonly targetSpaceDid: string;

  /** Link-carried confidentiality class. */
  readonly linkConfId: ConfClassId;

  /** Link-carried integrity record. */
  readonly linkIntegId: IntegRecordId;
}

/** Redacted scalar value emitted over the wire with kernel caps replaced. */
export type WireScalarValue =
  | null
  | boolean
  | number
  | string
  | { readonly kind: "bigint"; readonly value: string }
  | { readonly kind: "bytes"; readonly hex: string }
  | {
    readonly kind: "session-handle";
    readonly token: string;
    readonly right: CapabilityRef["right"];
  }
  | readonly WireScalarValue[]
  | { readonly [key: string]: WireScalarValue };

/** Viewer-cleared wire row with kernel `CapabilityRef`s replaced by tokens. */
export interface WireViewRow {
  /** Primary key or composite join/group key. */
  readonly primaryKey: string;

  /** Wire-safe slot values. */
  readonly values: readonly WireScalarValue[];

  /** Effective row confidentiality class. */
  readonly confId: ConfClassId;

  /** Effective row integrity record. */
  readonly integId: IntegRecordId;
}

interface SessionHandleEntry {
  readonly token: string;
  readonly cap: CapabilityRef;
  readonly createdByClient: boolean;
}

/**
 * CFC §17.1 session-bound capability handle table mapping kernel
 * `CapabilityRef`s to opaque `sh_*` wire tokens and refusing any incoming
 * client event referencing a handle not issued to or created by that session
 * before any handler runs.
 */
export class SessionCapabilityTable {
  readonly #sessions = new Map<
    string,
    {
      readonly byToken: Map<string, SessionHandleEntry>;
      readonly tokenByCapKey: Map<string, string>;
      nextIndex: number;
    }
  >();

  //
  // Instance members
  //

  /** Issues (or reuses) a session-bound `sh_*` token for `cap` in `sessionId`. */
  issue(sessionId: string, cap: CapabilityRef): string {
    return this.#mint(sessionId, cap, false);
  }

  /** Registers a capability handle created locally by `sessionId`. */
  registerClientCreated(sessionId: string, cap: CapabilityRef): string {
    return this.#mint(sessionId, cap, true);
  }

  /**
   * Resolves `token` within `sessionId`, throwing
   * `UnauthorizedCapabilityHandleError` if unissued or owned by another
   * session.
   */
  resolve(sessionId: string, token: string): CapabilityRef {
    const entry = this.#sessions.get(sessionId)?.byToken.get(token);
    if (entry === undefined) {
      throw new UnauthorizedCapabilityHandleError(
        `Capability handle ${token} is not issued to session ${sessionId}`,
      );
    }
    return entry.cap;
  }

  /** Returns the `CapabilityRef` for `token` in `sessionId`, or `undefined`. */
  tryResolve(sessionId: string, token: string): CapabilityRef | undefined {
    return this.#sessions.get(sessionId)?.byToken.get(token)?.cap;
  }

  /** Lists all wire handle descriptors issued to `sessionId`. */
  exportSessionHandles(
    sessionId: string,
  ): Readonly<Record<string, SessionWireHandle>> {
    const session = this.#sessions.get(sessionId);
    if (session === undefined) {
      return {};
    }
    const out: Record<string, SessionWireHandle> = {};
    for (const [token, entry] of session.byToken) {
      out[token] = {
        token,
        right: entry.cap.right,
        targetSpaceDid: entry.cap.targetSpaceDid,
        linkConfId: entry.cap.linkConfId,
        linkIntegId: entry.cap.linkIntegId,
      };
    }
    return out;
  }

  /**
   * Validates every handle token in `handleTokens` against `sessionId` before
   * invoking `handler`, guaranteeing `handler` never runs on unissued handles.
   */
  executeGuardedHandler<T>(
    sessionId: string,
    handleTokens: readonly string[],
    handler: (resolvedCaps: readonly CapabilityRef[]) => T,
  ): T {
    const resolved: CapabilityRef[] = [];
    for (const token of handleTokens) {
      resolved.push(this.resolve(sessionId, token));
    }
    return handler(resolved);
  }

  /** Redacts a `ScalarValue` tree into wire form, minting `sh_*` tokens. */
  redactScalarForSession(
    sessionId: string,
    value: ScalarValue,
  ): WireScalarValue {
    if (value === null) return null;
    if (
      typeof value === "boolean" ||
      typeof value === "number" ||
      typeof value === "string"
    ) {
      return value;
    }
    if (typeof value === "bigint") {
      return { kind: "bigint", value: value.toString() };
    }
    if (value instanceof Uint8Array) {
      return { kind: "bytes", hex: bytesToHex(value) };
    }
    if (isCapabilityRef(value)) {
      const token = this.issue(sessionId, value);
      return { kind: "session-handle", token, right: value.right };
    }
    if (Array.isArray(value)) {
      return value.map((item) => this.redactScalarForSession(sessionId, item));
    }
    if (isObjectNotArray(value)) {
      const out: Record<string, WireScalarValue> = {};
      for (const [k, v] of Object.entries(value)) {
        out[k] = this.redactScalarForSession(sessionId, v as ScalarValue);
      }
      return out;
    }
    return null;
  }

  /** Revokes all handles belonging to `sessionId`. */
  clearSession(sessionId: string): void {
    this.#sessions.delete(sessionId);
  }

  /** Helper minting or deduplicating a session-scoped capability token. */
  #mint(
    sessionId: string,
    cap: CapabilityRef,
    createdByClient: boolean,
  ): string {
    let session = this.#sessions.get(sessionId);
    if (session === undefined) {
      session = {
        byToken: new Map(),
        tokenByCapKey: new Map(),
        nextIndex: 1,
      };
      this.#sessions.set(sessionId, session);
    }
    const capKey = `${cap.right}|${cap.targetSpaceDid}|${cap.handleId}|${
      cap.grantId ?? ""
    }|${cap.linkConfId}|${cap.linkIntegId}`;
    const existing = session.tokenByCapKey.get(capKey);
    if (existing !== undefined) {
      return existing;
    }
    const token = `sh_${session.nextIndex++}`;
    session.tokenByCapKey.set(capKey, token);
    session.byToken.set(token, { token, cap, createdByClient });
    return token;
  }
}

/** Space runtime binding used by {@link ServerFirstScreenAssembler}. */
export interface SpaceRuntimeBinding {
  /** Hosted space DID. */
  readonly spaceDid: string;

  /** Durable or in-memory `TupleStore`. */
  readonly store: TupleStore;

  /** Demand IVM engine serving compiled views over `store`. */
  readonly ivm: DemandIvmEngine;

  /** Split CFC engine serving Stage 1/2 security checks. */
  readonly cfcEngine: SplitCfcEngine;

  /** Compiled `PlanBundle` owning surfaces and operators. */
  readonly bundle: PlanBundle;

  /** Optional map from operator ID to registered `DemandIvmEngine` `viewId`. */
  readonly viewIdByOperatorId?: Readonly<Record<string, string>>;
}

/** Configuration options for {@link ServerFirstScreenAssembler}. */
export interface ServerFirstScreenAssemblerOptions {
  /** Primary space entered by navigation. */
  readonly primarySpace: SpaceRuntimeBinding;

  /** Companion spaces referenced by `surface.firstScreenCompanionEdges`. */
  readonly companionSpaces?:
    | ReadonlyMap<string, SpaceRuntimeBinding>
    | Readonly<Record<string, SpaceRuntimeBinding>>;

  /** Optional shared `SessionCapabilityTable` (`new` instance by default). */
  readonly capabilityTable?: SessionCapabilityTable;

  /** Optional shared §18.4 `CfcTrustedRenderProfile`. */
  readonly renderProfile?: CfcTrustedRenderProfile;

  /** CSS theme custom properties flushed in Mode C `headChunk`. */
  readonly themeTokens?: Readonly<Record<string, string>>;

  /** Module preload URLs flushed in Mode C `headChunk`. */
  readonly modulePreloadUrls?: readonly string[];
}

/** Pre-hydration composer action queued before hydration finishes. */
export interface PreHydrationComposerIntent {
  /** Local draft message or input text. */
  readonly text: string;

  /** Target action name (`"sendMessage"` default). */
  readonly actionName?: string;

  /** Optional session capability token referenced by the action. */
  readonly handleToken?: string;
}

/** Request parameters for cold-load Modes A, B, and C. */
export interface FirstScreenRequest {
  /** Authenticated client session identifier. */
  readonly sessionId: string;

  /** Target `UiSurfaceManifest.surfaceId`. */
  readonly surfaceId: string;

  /** Viewer security context. */
  readonly actorContext: ActorContext;

  /** Viewer personal `.uhot` partition DID (defaults to `actorContext.viewerPrincipal`). */
  readonly includeUserPartitionDid?: string;

  /** Viewer locale (`"en-US"` default). */
  readonly viewerLocale?: string;

  /** Viewer timezone (`"UTC"` default). */
  readonly viewerTimezone?: string;

  /** Optional IVM row evaluation mode override (`"cleared"` default). */
  readonly rowModeOverride?: RowMode;

  /** Simulated one-way RTT in milliseconds for Mode C head flush metadata. */
  readonly oneWayRttMs?: number;

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Multiplexed Mode A JSON/CBOR-equivalent bootstrap frame. */
export interface ModeABootstrapFrame {
  /** Delivery mode tag. */
  readonly mode: "mode-a";

  /** Content-addressed `PlanBundle` digest. */
  readonly planHash: ContentDigest;

  /** Target `UiSurfaceManifest`. */
  readonly surface: UiSurfaceManifest;

  /** Viewer-cleared primary rows with opaque `sh_*` capability tokens. */
  readonly primaryRows: readonly WireViewRow[];

  /** Viewer-cleared companion rows keyed by `edgeName`. */
  readonly companionRows: Readonly<Record<string, readonly WireViewRow[]>>;

  /** Session-bound opaque capability descriptors. */
  readonly sessionHandles: Readonly<Record<string, SessionWireHandle>>;

  /** Monotonic sequence vector across primary, `.uhot`, and companion spaces. */
  readonly renderSeqVector: Readonly<Record<string, SeqNo>>;

  /** Demand states observed on primary and companion pulls. */
  readonly demandStates: Readonly<Record<string, DemandState>>;

  /** Encoded wire payload bytes (`<= 65_536`). */
  readonly wireBytes: Uint8Array;

  /** Encoded wire payload byte length (`<= 65_536`). */
  readonly wireByteLength: number;

  /** Server assembly duration in milliseconds. */
  readonly assemblyLatencyMs: number;
}

/** Pre-bound Mode B template hole evaluated and formatted on the server. */
export interface ModeBBoundSlot {
  /** Template hole name (`holeName`). */
  readonly holeName: string;

  /** Sink class enforced under §18.4. */
  readonly sinkClass: TrustedSinkClass;

  /** Formatted display text (`"[redacted]"` when blocked). */
  readonly formattedValue: string;

  /** Whether §18.4 admitted the slot. */
  readonly admitted: boolean;

  /** Blocking reason when `admitted === false`. */
  readonly reason?: string;
}

/** Pre-bound Mode B row frame for primary or companion results. */
export interface ModeBBoundRow {
  /** Row primary key. */
  readonly primaryKey: string;

  /** Enclosing `<cf-cfc-authorship>` ID. */
  readonly authorshipId: string;

  /** Whether any blocked slot caused the enclosing authorship to redact. */
  readonly authorshipRedacted: boolean;

  /** Bound template holes for this row. */
  readonly slots: readonly ModeBBoundSlot[];
}

/** Server-evaluated Mode B bootstrap frame (`< 15 KB` shim + bound slots). */
export interface ModeBBootstrapFrame {
  /** Delivery mode tag. */
  readonly mode: "mode-b";

  /** Content-addressed `PlanBundle` digest. */
  readonly planHash: ContentDigest;

  /** Target surface ID. */
  readonly surfaceId: string;

  /** Viewer locale used during server formatting. */
  readonly locale: string;

  /** Viewer timezone used during server formatting. */
  readonly timezone: string;

  /** Server-bound primary row slots. */
  readonly boundRows: readonly ModeBBoundRow[];

  /** Server-bound companion row slots keyed by `edgeName`. */
  readonly companionRows: Readonly<Record<string, readonly ModeBBoundRow[]>>;

  /** Pre-minted action tokens (`submitComposer`, etc.). */
  readonly actionTokens: Readonly<Record<string, string>>;

  /** Session-bound opaque capability descriptors. */
  readonly sessionHandles: Readonly<Record<string, SessionWireHandle>>;

  /** Monotonic sequence vector across primary, `.uhot`, and companion spaces. */
  readonly renderSeqVector: Readonly<Record<string, SeqNo>>;

  /** Inline JS bootstrap shim source (`< 15_360` bytes). */
  readonly shimSource: string;

  /** Byte length of `shimSource` (`< 15_360`). */
  readonly shimByteLength: number;

  /** Encoded wire payload bytes (`<= 65_536`). */
  readonly wireBytes: Uint8Array;

  /** Encoded wire payload byte length (`<= 65_536`). */
  readonly wireByteLength: number;

  /** Server assembly duration in milliseconds. */
  readonly assemblyLatencyMs: number;
}

/** Interactive pre-WASM HTML + composer queue produced from a Mode B frame. */
export interface ModeBStampedBootstrap {
  /** Interactive server-stamped HTML document fragment. */
  readonly html: string;

  /** Active pre-WASM composer queue accepting intents immediately. */
  readonly composerQueue: {
    enqueueIntent(text: string, handleToken?: string): {
      readonly text: string;
      readonly actionToken: string;
    };
    pendingIntents(): readonly {
      readonly text: string;
      readonly actionToken: string;
    }[];
  };

  /** Bound `SlotBindingHandle`s ready for immediate local typing. */
  readonly slotHandles: ReadonlyMap<string, SlotBindingHandle<string>>;
}

/** Chunk 1 of a Mode C streaming navigation response (`headChunk`). */
export interface ModeCHeadChunk {
  /** Chunk discriminant. */
  readonly kind: "head";

  /** Simulated flush timestamp (`oneWayRttMs`, prior to DB wake). */
  readonly flushedAtMs: number;

  /** HTML `<head>` prefix with CSS theme tokens and `<link rel="modulepreload">`. */
  readonly html: string;

  /** Byte length of `html`. */
  readonly byteLength: number;
}

/** Chunk 2 of a Mode C streaming navigation response (`dsdBodyChunk`). */
export interface ModeCDSDBodyChunk {
  /** Chunk discriminant. */
  readonly kind: "dsd-body";

  /** Authenticated DSD HTML verified by §18.4 `CfcTrustedRenderProfile`. */
  readonly html: string;

  /** `<cf-cfc-authorship>` IDs marked `data-cfc-redacted="true"`. */
  readonly redactedAuthorshipIds: readonly string[];

  /** Number of slots blocked by §18.4 before HTML emission. */
  readonly blockedSlotCount: number;

  /** Byte length of `html`. */
  readonly byteLength: number;
}

/** Chunk 3 of a Mode C streaming navigation response (`adoptionChunk`). */
export interface ModeCAdoptionChunk {
  /** Chunk discriminant. */
  readonly kind: "adoption";

  /** Content-addressed `PlanBundle` digest. */
  readonly planHash: ContentDigest;

  /** Target surface ID. */
  readonly surfaceId: string;

  /** Monotonic sequence vector across primary, `.uhot`, and companion spaces. */
  readonly renderSeqVector: Readonly<Record<string, SeqNo>>;

  /** Per-row wire label IDs (`confId`, `integId`). */
  readonly wireLabelIds: Readonly<
    Record<
      string,
      { readonly confId: ConfClassId; readonly integId: IntegRecordId }
    >
  >;

  /** Session-bound opaque capability descriptors. */
  readonly sessionHandles: Readonly<Record<string, SessionWireHandle>>;

  /** Initial primary rows matching the emitted DSD nodes. */
  readonly initialRows: readonly WireViewRow[];

  /** Initial companion rows matching the emitted DSD companion nodes. */
  readonly companionRows: Readonly<Record<string, readonly WireViewRow[]>>;

  /** Pre-hydration composer queue shim (`< 5_120` bytes). */
  readonly composerShimSource: string;

  /** Byte length of `composerShimSource` (`< 5_120`). */
  readonly composerShimByteLength: number;

  /** Encoded adoption JSON byte length. */
  readonly wireByteLength: number;

  /** Total Mode C server assembly duration in milliseconds. */
  readonly assemblyLatencyMs: number;
}

/** Union of all three Mode C streaming navigation chunks. */
export type ModeCStreamChunk =
  | ModeCHeadChunk
  | ModeCDSDBodyChunk
  | ModeCAdoptionChunk;

/** Tuple or record representation of the 3 Mode C chunks. */
export interface ModeCChunkBundle {
  readonly headChunk: ModeCHeadChunk;
  readonly dsdBodyChunk: ModeCDSDBodyChunk;
  readonly adoptionChunk: ModeCAdoptionChunk;
}

/** Result of adopting Mode C DSD nodes and replaying pre-hydration intents. */
export interface ModeCAdoptionResult {
  /** Number of DSD `<template shadowrootmode="open">` nodes adopted. */
  readonly adoptedNodeCount: number;

  /** DOM slot mutations incurred during adoption (`0`). */
  readonly domSlotMutations: number;

  /** Additional client↔server round trips performed during adoption (`0`). */
  readonly roundTripsAdded: number;

  /** Pre-hydration composer intents replayed after adoption. */
  readonly replayedIntents: readonly PreHydrationComposerIntent[];

  /** Adopted slot handles indexed by `rowKey:holeName`. */
  readonly slotHandles: ReadonlyMap<string, SlotBindingHandle<string>>;

  /** Reconciled `renderSeqVector`. */
  readonly renderSeqVector: Readonly<Record<string, SeqNo>>;
}

interface FirstScreenEvaluatedPass {
  readonly surface: UiSurfaceManifest;
  readonly primaryResult: ViewPullResult;
  readonly companionResults: Readonly<Record<string, ViewPullResult>>;
  readonly renderSeqVector: Readonly<Record<string, SeqNo>>;
  readonly demandStates: Readonly<Record<string, DemandState>>;
}

function escapeHtml(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}

function formatSlotValue(
  value: ScalarValue,
  locale: string,
  timezone: string,
): string {
  if (value === null || value === undefined) return "";
  if (typeof value === "string") return value;
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "bigint") {
    return new Intl.NumberFormat(locale).format(value);
  }
  if (typeof value === "number") {
    return new Intl.NumberFormat(locale).format(value);
  }
  if (isObjectNotArray(value) && typeof value.epochMs === "number") {
    return new Intl.DateTimeFormat(locale, {
      timeZone: timezone,
      dateStyle: "short",
      timeStyle: "short",
    }).format(new Date(value.epochMs));
  }
  if (isCapabilityRef(value)) {
    return `[cap:${value.right}]`;
  }
  return JSON.stringify(value);
}

/**
 * Extracts `<img ... src="...">` or raw URL strings when inspecting a
 * `remote_load` template slot value.
 */
function extractRemoteLoadUrl(rawText: string): string | undefined {
  const imgMatch = rawText.match(/src\s*=\s*["']([^"']+)["']/i);
  if (imgMatch !== null) {
    return imgMatch[1];
  }
  if (
    rawText.startsWith("https://") ||
    rawText.startsWith("http://") ||
    rawText.startsWith("data:") ||
    rawText.startsWith("blob:")
  ) {
    return rawText;
  }
  return undefined;
}

/**
 * Single-pass cold-load assembler supporting Mode A (multiplexed wire frame),
 * Mode B (server-bound HTML + `< 15 KB` shim), and Mode C (3-chunk streaming
 * DSD with server-side §18.4 enforcement and `0`-mutation client adoption).
 */
export class ServerFirstScreenAssembler {
  readonly #primarySpace: SpaceRuntimeBinding;
  readonly #companionSpaces = new Map<string, SpaceRuntimeBinding>();
  readonly #capabilityTable: SessionCapabilityTable;
  readonly #renderProfile: CfcTrustedRenderProfile;
  readonly #themeTokens: Readonly<Record<string, string>>;
  readonly #modulePreloadUrls: readonly string[];

  /** Constructs a first-screen assembler over primary and companion spaces. */
  constructor(options: ServerFirstScreenAssemblerOptions) {
    this.#primarySpace = options.primarySpace;
    if (options.companionSpaces instanceof Map) {
      for (const [did, binding] of options.companionSpaces) {
        this.#companionSpaces.set(did, binding);
      }
    } else if (options.companionSpaces !== undefined) {
      for (const [did, binding] of Object.entries(options.companionSpaces)) {
        this.#companionSpaces.set(did, binding);
      }
    }
    this.#capabilityTable = options.capabilityTable ??
      new SessionCapabilityTable();
    this.#renderProfile = options.renderProfile ??
      new CfcTrustedRenderProfile(options.primarySpace.cfcEngine);
    this.#themeTokens = options.themeTokens ?? {
      "--cf-bg": "#ffffff",
      "--cf-fg": "#111827",
      "--cf-accent": "#2563eb",
    };
    this.#modulePreloadUrls = options.modulePreloadUrls ?? [
      "/assets/compiled-runtime.wasm",
      "/assets/cf-shell.js",
    ];
  }

  //
  // Instance members
  //

  /** Session-bound capability handle table owned by this assembler. */
  get capabilityTable(): SessionCapabilityTable {
    return this.#capabilityTable;
  }

  /** CFC §18.4 render profile enforced across Mode B and Mode C output. */
  get renderProfile(): CfcTrustedRenderProfile {
    return this.#renderProfile;
  }

  /**
   * Executes Mode A (`1` RTT): wakes `COLD` primary/companion stores, pulls the
   * primary surface + `.uhot` overlay + `firstScreenCompanionEdges` in one pass,
   * and emits a compact `ModeABootstrapFrame` (`<= 65_536` bytes).
   */
  assembleModeA(request: FirstScreenRequest): ModeABootstrapFrame {
    const startMs = performance.now();
    const pass = this.#evaluateFirstScreenPass(request);
    if (request.counters !== undefined) {
      request.counters.clientRoundTripCount += 1;
    }

    const primaryRows = this.#toWireRows(
      request.sessionId,
      pass.primaryResult.rows,
    );
    const companionRows: Record<string, readonly WireViewRow[]> = {};
    for (const [edgeName, result] of Object.entries(pass.companionResults)) {
      companionRows[edgeName] = this.#toWireRows(
        request.sessionId,
        result.rows,
      );
    }

    const sessionHandles = this.#capabilityTable.exportSessionHandles(
      request.sessionId,
    );
    const wirePayload = {
      mode: "mode-a",
      planHash: this.#primarySpace.bundle.planHash,
      surfaceId: pass.surface.surfaceId,
      primaryRows,
      companionRows,
      sessionHandles,
      renderSeqVector: pass.renderSeqVector,
    };
    const wireBytes = TEXT_ENCODER.encode(JSON.stringify(wirePayload));
    const assemblyLatencyMs = performance.now() - startMs;

    return {
      mode: "mode-a",
      planHash: this.#primarySpace.bundle.planHash,
      surface: pass.surface,
      primaryRows,
      companionRows,
      sessionHandles,
      renderSeqVector: pass.renderSeqVector,
      demandStates: pass.demandStates,
      wireBytes,
      wireByteLength: wireBytes.byteLength,
      assemblyLatencyMs,
    };
  }

  /**
   * Executes Mode B (`1` RTT): evaluates Tier-2 clearance, locale/timezone
   * formatting, §18.4 `CfcTrustedRenderProfile`, and template-hole bindings on
   * the server, returning pre-bound slot frames + `< 15 KB` shim.
   */
  assembleModeB(request: FirstScreenRequest): ModeBBootstrapFrame {
    const startMs = performance.now();
    const locale = request.viewerLocale ?? "en-US";
    const timezone = request.viewerTimezone ?? "UTC";
    const pass = this.#evaluateFirstScreenPass(request);
    if (request.counters !== undefined) {
      request.counters.clientRoundTripCount += 1;
    }

    const boundRows = this.#bindRowsModeB(
      pass.surface,
      pass.primaryResult.rows,
      request.actorContext,
      locale,
      timezone,
      request.counters,
    );
    const companionRows: Record<string, readonly ModeBBoundRow[]> = {};
    for (const [edgeName, result] of Object.entries(pass.companionResults)) {
      companionRows[edgeName] = this.#bindCompanionRowsModeB(
        edgeName,
        result.rows,
        request.actorContext,
        locale,
        timezone,
        request.counters,
      );
    }

    // Mint wire handles for any capabilities inside rows before exporting.
    this.#toWireRows(request.sessionId, pass.primaryResult.rows);
    for (const result of Object.values(pass.companionResults)) {
      this.#toWireRows(request.sessionId, result.rows);
    }
    const sessionHandles = this.#capabilityTable.exportSessionHandles(
      request.sessionId,
    );

    const actionSeed = TEXT_ENCODER.encode(
      `${request.sessionId}|${this.#primarySpace.bundle.planHash}|${pass.surface.surfaceId}`,
    );
    const actionTokens: Record<string, string> = {
      composerSubmit: `act_${bytesToHex(blake3(actionSeed, { dkLen: 8 }))}`,
    };

    const shimBytes = TEXT_ENCODER.encode(MODE_B_CLIENT_SHIM_SOURCE);
    const wirePayload = {
      mode: "mode-b",
      planHash: this.#primarySpace.bundle.planHash,
      surfaceId: pass.surface.surfaceId,
      boundRows,
      companionRows,
      actionTokens,
      sessionHandles,
      renderSeqVector: pass.renderSeqVector,
    };
    const wireBytes = TEXT_ENCODER.encode(JSON.stringify(wirePayload));
    const assemblyLatencyMs = performance.now() - startMs;

    return {
      mode: "mode-b",
      planHash: this.#primarySpace.bundle.planHash,
      surfaceId: pass.surface.surfaceId,
      locale,
      timezone,
      boundRows,
      companionRows,
      actionTokens,
      sessionHandles,
      renderSeqVector: pass.renderSeqVector,
      shimSource: MODE_B_CLIENT_SHIM_SOURCE,
      shimByteLength: shimBytes.byteLength,
      wireBytes,
      wireByteLength: wireBytes.byteLength,
      assemblyLatencyMs,
    };
  }

  /**
   * Executes Mode C (`1` streaming navigation = `clientRoundTripCount += 1`):
   * yields `headChunk` immediately *before* DB wake completes, then wakes and
   * evaluates primary + companion spaces and emits §18.4-enforced `dsdBodyChunk`
   * followed by `adoptionChunk`.
   */
  async *streamModeC(
    request: FirstScreenRequest,
  ): AsyncGenerator<ModeCStreamChunk, void, void> {
    const startMs = performance.now();
    if (request.counters !== undefined) {
      request.counters.clientRoundTripCount += 1;
    }

    // 1. Flush `<head>`, theme tokens, and modulepreload before waking DB.
    const cssVars = Object.entries(this.#themeTokens)
      .map(([k, v]) => `${k}:${v}`)
      .join(";");
    const preloadLinks = this.#modulePreloadUrls
      .map((url) => `<link rel="modulepreload" href="${escapeHtml(url)}">`)
      .join("");
    const headHtml =
      `<!doctype html><html><head><meta charset="utf-8"><style>:root{${cssVars}}</style>${preloadLinks}</head>`;
    const headChunk: ModeCHeadChunk = {
      kind: "head",
      flushedAtMs: request.oneWayRttMs ?? 0,
      html: headHtml,
      byteLength: TEXT_ENCODER.encode(headHtml).byteLength,
    };
    yield headChunk;

    // Yield one microtask turn so streaming consumers observe chunk 1 prior to wake.
    await Promise.resolve();

    // 2. Wake COLD stores, evaluate primary + companions, enforce §18.4 server-side.
    const pass = this.#evaluateFirstScreenPass(request);
    const dsdResult = this.#renderDsdBody(
      pass.surface,
      pass.primaryResult.rows,
      pass.companionResults,
      request.actorContext,
      request.counters,
    );
    const dsdBodyChunk: ModeCDSDBodyChunk = {
      kind: "dsd-body",
      html: dsdResult.html,
      redactedAuthorshipIds: dsdResult.redactedAuthorshipIds,
      blockedSlotCount: dsdResult.blockedSlotCount,
      byteLength: TEXT_ENCODER.encode(dsdResult.html).byteLength,
    };
    yield dsdBodyChunk;

    // 3. Emit trailing adoption vector + `< 5 KB` composer intent shim.
    const initialRows = this.#toWireRows(
      request.sessionId,
      pass.primaryResult.rows,
    );
    const companionRows: Record<string, readonly WireViewRow[]> = {};
    for (const [edgeName, result] of Object.entries(pass.companionResults)) {
      companionRows[edgeName] = this.#toWireRows(
        request.sessionId,
        result.rows,
      );
    }

    const wireLabelIds: Record<
      string,
      { readonly confId: ConfClassId; readonly integId: IntegRecordId }
    > = {};
    for (const row of pass.primaryResult.rows) {
      wireLabelIds[row.primaryKey] = {
        confId: row.confId,
        integId: row.integId,
      };
    }
    const sessionHandles = this.#capabilityTable.exportSessionHandles(
      request.sessionId,
    );
    const composerShimBytes = TEXT_ENCODER.encode(MODE_C_COMPOSER_SHIM_SOURCE);
    const adoptionWireBytes = TEXT_ENCODER.encode(
      JSON.stringify({
        planHash: this.#primarySpace.bundle.planHash,
        surfaceId: pass.surface.surfaceId,
        renderSeqVector: pass.renderSeqVector,
        wireLabelIds,
        sessionHandles,
        initialRows,
        companionRows,
      }),
    );

    const adoptionChunk: ModeCAdoptionChunk = {
      kind: "adoption",
      planHash: this.#primarySpace.bundle.planHash,
      surfaceId: pass.surface.surfaceId,
      renderSeqVector: pass.renderSeqVector,
      wireLabelIds,
      sessionHandles,
      initialRows,
      companionRows,
      composerShimSource: MODE_C_COMPOSER_SHIM_SOURCE,
      composerShimByteLength: composerShimBytes.byteLength,
      wireByteLength: adoptionWireBytes.byteLength,
      assemblyLatencyMs: performance.now() - startMs,
    };
    yield adoptionChunk;
  }

  /** Helper collecting all 3 chunks of `streamModeC()` into a bundle. */
  async assembleModeC(request: FirstScreenRequest): Promise<ModeCChunkBundle> {
    let headChunk: ModeCHeadChunk | undefined;
    let dsdBodyChunk: ModeCDSDBodyChunk | undefined;
    let adoptionChunk: ModeCAdoptionChunk | undefined;
    for await (const chunk of this.streamModeC(request)) {
      if (chunk.kind === "head") headChunk = chunk;
      else if (chunk.kind === "dsd-body") dsdBodyChunk = chunk;
      else adoptionChunk = chunk;
    }
    if (
      headChunk === undefined ||
      dsdBodyChunk === undefined ||
      adoptionChunk === undefined
    ) {
      throw new Error("Incomplete Mode C stream");
    }
    return { headChunk, dsdBodyChunk, adoptionChunk };
  }

  /**
   * Helper waking primary/companion `COLD` stores and pulling primary + all
   * `surface.firstScreenCompanionEdges` in one parallel server pass.
   */
  #evaluateFirstScreenPass(
    request: FirstScreenRequest,
  ): FirstScreenEvaluatedPass {
    const surface = this.#primarySpace.bundle.surfaces.find(
      (s) => s.surfaceId === request.surfaceId,
    );
    if (surface === undefined) {
      throw new Error(`Unknown UiSurfaceManifest ${request.surfaceId}`);
    }

    const userPartitionDid = request.includeUserPartitionDid ??
      request.actorContext.viewerPrincipal;
    const rowMode = request.rowModeOverride ?? "cleared";

    const primaryViewId = this.#resolveViewId(
      this.#primarySpace,
      surface.sourceOperatorId,
    );
    const primaryResult = this.#primarySpace.ivm.pull(primaryViewId, {
      actorContext: request.actorContext,
      includeUserPartitionDid: userPartitionDid,
      rowModeOverride: rowMode,
      counters: request.counters,
    });
    if (this.#primarySpace.store.isParkedCold()) {
      this.#primarySpace.store.wakeFromCold();
    }

    const companionResults: Record<string, ViewPullResult> = {};
    const demandStates: Record<string, DemandState> = {
      primary: primaryResult.demandState,
    };
    const renderSeqVector: Record<string, SeqNo> = {
      [this.#primarySpace.spaceDid]: this.#primarySpace.store.headSeq(),
    };
    if (userPartitionDid !== undefined) {
      renderSeqVector[`user:${userPartitionDid}`] = this.#primarySpace.store
        .userHeadSeq(userPartitionDid);
    }

    for (const edge of surface.firstScreenCompanionEdges) {
      const targetDid = edge.targetSpaceDid ?? this.#primarySpace.spaceDid;
      const spaceBinding = targetDid === this.#primarySpace.spaceDid
        ? this.#primarySpace
        : this.#companionSpaces.get(targetDid);
      if (spaceBinding === undefined) {
        throw new Error(
          `Missing companion space binding for ${targetDid} (edge ${edge.edgeName})`,
        );
      }
      const edgeViewId = this.#resolveViewId(
        spaceBinding,
        edge.subPlanOperatorId,
      );
      const edgeRes = spaceBinding.ivm.pull(edgeViewId, {
        actorContext: request.actorContext,
        includeUserPartitionDid: userPartitionDid,
        rowModeOverride: rowMode,
        counters: request.counters,
      });
      if (spaceBinding.store.isParkedCold()) {
        spaceBinding.store.wakeFromCold();
      }
      companionResults[edge.edgeName] = edgeRes;
      demandStates[edge.edgeName] = edgeRes.demandState;
      renderSeqVector[spaceBinding.spaceDid] = spaceBinding.store.headSeq();
    }

    return {
      surface,
      primaryResult,
      companionResults,
      renderSeqVector,
      demandStates,
    };
  }

  /** Helper resolving an operator ID to its registered `DemandIvmEngine` view ID. */
  #resolveViewId(
    binding: SpaceRuntimeBinding,
    operatorId: string,
  ): string {
    return binding.viewIdByOperatorId?.[operatorId] ?? operatorId;
  }

  /** Helper converting `ViewOutputRow`s into session-redacted wire rows. */
  #toWireRows(
    sessionId: string,
    rows: readonly ViewOutputRow[],
  ): readonly WireViewRow[] {
    return rows.map((row) => ({
      primaryKey: row.primaryKey,
      values: row.values.map((val) =>
        this.#capabilityTable.redactScalarForSession(sessionId, val)
      ),
      confId: row.confId,
      integId: row.integId,
    }));
  }

  /** Helper evaluating Mode B server slot bindings + §18.4 gates. */
  #bindRowsModeB(
    surface: UiSurfaceManifest,
    rows: readonly ViewOutputRow[],
    actorContext: ActorContext,
    locale: string,
    timezone: string,
    counters?: WorkCounters,
  ): readonly ModeBBoundRow[] {
    return rows.map((row) => {
      const authorshipId = `auth:${surface.surfaceId}:${row.primaryKey}`;
      this.#renderProfile.registerAuthorshipBoundary(authorshipId);
      const slots: ModeBBoundSlot[] = [];
      for (const binding of surface.slotBindings) {
        const rawVal = row.values[binding.slotId] ?? null;
        const formatted = formatSlotValue(rawVal, locale, timezone);
        const remoteUrl = binding.sinkClass === "remote_load"
          ? extractRemoteLoadUrl(formatted)
          : undefined;
        const evalRes = this.#renderProfile.evaluateSlot(
          {
            slotKey: `${row.primaryKey}:${binding.holeName}`,
            sinkClass: binding.sinkClass,
            confId: row.confId,
            integId: row.integId,
            actorContext,
            authorshipBoundaryId: authorshipId,
            remoteUrl,
          },
          counters,
        );
        slots.push({
          holeName: binding.holeName,
          sinkClass: binding.sinkClass,
          formattedValue: evalRes.admitted ? formatted : "[redacted]",
          admitted: evalRes.admitted,
          ...(evalRes.reason !== undefined ? { reason: evalRes.reason } : {}),
        });
      }
      return {
        primaryKey: row.primaryKey,
        authorshipId,
        authorshipRedacted: this.#renderProfile.isAuthorshipRedacted(
          authorshipId,
        ),
        slots,
      };
    });
  }

  /** Helper binding companion rows in Mode B under §18.4 `display`. */
  #bindCompanionRowsModeB(
    edgeName: string,
    rows: readonly ViewOutputRow[],
    actorContext: ActorContext,
    locale: string,
    timezone: string,
    counters?: WorkCounters,
  ): readonly ModeBBoundRow[] {
    return rows.map((row) => {
      const authorshipId = `auth:companion:${edgeName}:${row.primaryKey}`;
      this.#renderProfile.registerAuthorshipBoundary(authorshipId);
      const slots: ModeBBoundSlot[] = row.values.map((val, idx) => {
        const formatted = formatSlotValue(val, locale, timezone);
        const evalRes = this.#renderProfile.evaluateSlot(
          {
            slotKey: `${edgeName}:${row.primaryKey}:slot_${idx}`,
            sinkClass: "display",
            confId: row.confId,
            integId: row.integId,
            actorContext,
            authorshipBoundaryId: authorshipId,
          },
          counters,
        );
        return {
          holeName: `slot_${idx}`,
          sinkClass: "display",
          formattedValue: evalRes.admitted ? formatted : "[redacted]",
          admitted: evalRes.admitted,
          ...(evalRes.reason !== undefined ? { reason: evalRes.reason } : {}),
        };
      });
      return {
        primaryKey: row.primaryKey,
        authorshipId,
        authorshipRedacted: this.#renderProfile.isAuthorshipRedacted(
          authorshipId,
        ),
        slots,
      };
    });
  }

  /**
   * Helper rendering authenticated DSD HTML for Mode C while enforcing §18.4
   * `CfcTrustedRenderProfile` before any HTML byte leaves the server.
   */
  #renderDsdBody(
    surface: UiSurfaceManifest,
    primaryRows: readonly ViewOutputRow[],
    companionResults: Readonly<Record<string, ViewPullResult>>,
    actorContext: ActorContext,
    counters?: WorkCounters,
  ): {
    readonly html: string;
    readonly redactedAuthorshipIds: readonly string[];
    readonly blockedSlotCount: number;
  } {
    const redactedAuthorshipIds: string[] = [];
    let blockedSlotCount = 0;
    const rowHtmlParts: string[] = [];

    for (const row of primaryRows) {
      const authorshipId = `auth:${surface.surfaceId}:${row.primaryKey}`;
      this.#renderProfile.registerAuthorshipBoundary(authorshipId);
      const slotParts: string[] = [];
      for (const binding of surface.slotBindings) {
        const rawVal = row.values[binding.slotId] ?? null;
        const textVal = rawVal === null ? "" : String(rawVal);
        const remoteUrl = binding.sinkClass === "remote_load"
          ? extractRemoteLoadUrl(textVal)
          : undefined;
        const evalRes = this.#renderProfile.evaluateSlot(
          {
            slotKey: `${row.primaryKey}:${binding.holeName}`,
            sinkClass: binding.sinkClass,
            confId: row.confId,
            integId: row.integId,
            actorContext,
            authorshipBoundaryId: authorshipId,
            remoteUrl,
          },
          counters,
        );
        if (!evalRes.admitted) {
          blockedSlotCount += 1;
          slotParts.push(
            `<span data-cf-slot="${
              escapeHtml(binding.holeName)
            }" data-cfc-blocked="true">[redacted]</span>`,
          );
        } else {
          slotParts.push(
            `<span data-cf-slot="${escapeHtml(binding.holeName)}">${
              escapeHtml(textVal)
            }</span>`,
          );
        }
      }
      const isRedacted = this.#renderProfile.isAuthorshipRedacted(authorshipId);
      if (isRedacted) {
        redactedAuthorshipIds.push(authorshipId);
      }
      rowHtmlParts.push(
        `<cf-cfc-authorship id="${escapeHtml(authorshipId)}" data-row-key="${
          escapeHtml(row.primaryKey)
        }" data-cfc-redacted="${isRedacted ? "true" : "false"}">` +
          `<template shadowrootmode="open"><div class="cf-row">${
            slotParts.join("")
          }</div></template></cf-cfc-authorship>`,
      );
    }

    const companionParts: string[] = [];
    for (const [edgeName, result] of Object.entries(companionResults)) {
      const items = result.rows
        .map((r) =>
          `<cf-badge data-edge="${escapeHtml(edgeName)}" data-row-key="${
            escapeHtml(r.primaryKey)
          }"><template shadowrootmode="open"><span>${
            escapeHtml(String(r.values[0] ?? r.primaryKey))
          }</span></template></cf-badge>`
        )
        .join("");
      companionParts.push(
        `<cf-companion data-edge="${
          escapeHtml(edgeName)
        }">${items}</cf-companion>`,
      );
    }

    const composerSlots = surface.userInputSlots
      .map((slotName) =>
        `<cf-input data-cf-input="${
          escapeHtml(slotName)
        }"><template shadowrootmode="open"><input name="${
          escapeHtml(slotName)
        }" /></template></cf-input>`
      )
      .join("");

    const html = `<body><cf-screen data-surface="${
      escapeHtml(surface.surfaceId)
    }"><template shadowrootmode="open"><cf-vstack><slot></slot></cf-vstack></template>${
      companionParts.join("")
    }<div data-cf-rows>${
      rowHtmlParts.join("")
    }</div>${composerSlots}</cf-screen></body>`;

    return {
      html,
      redactedAuthorshipIds,
      blockedSlotCount,
    };
  }
}

/**
 * Stamps a Mode B server frame into interactive HTML + working pre-WASM
 * composer queue so user input works before `.wasm` loads.
 */
export function stampModeBClientBootstrap(
  frame: ModeBBootstrapFrame,
): ModeBStampedBootstrap {
  const queue: { readonly text: string; readonly actionToken: string }[] = [];
  const slotHandles = new Map<string, SlotBindingHandle<string>>();

  const rowsHtml = frame.boundRows
    .map((row) => {
      const holes = row.slots
        .map((slot) => {
          const handleKey = `${row.primaryKey}:${slot.holeName}`;
          slotHandles.set(
            handleKey,
            new SlotBindingHandle<string>(handleKey, slot.formattedValue),
          );
          return `<span data-cf-slot="${
            escapeHtml(slot.holeName)
          }" data-admitted="${slot.admitted ? "true" : "false"}">${
            escapeHtml(slot.formattedValue)
          }</span>`;
        })
        .join("");
      return `<cf-cfc-authorship id="${
        escapeHtml(row.authorshipId)
      }" data-cfc-redacted="${
        row.authorshipRedacted ? "true" : "false"
      }">${holes}</cf-cfc-authorship>`;
    })
    .join("");

  const html = `<cf-screen data-surface="${
    escapeHtml(frame.surfaceId)
  }" data-mode="mode-b">${rowsHtml}<cf-input data-cf-input="composer"></cf-input><script>${frame.shimSource}</script></cf-screen>`;

  const defaultActionToken = frame.actionTokens.composerSubmit ?? "";
  return {
    html,
    composerQueue: {
      enqueueIntent(text: string, handleToken?: string) {
        const entry = {
          text,
          actionToken: handleToken ?? defaultActionToken,
        };
        queue.push(entry);
        return entry;
      },
      pendingIntents() {
        return queue.slice();
      },
    },
    slotHandles,
  };
}

/**
 * Adopts Mode C Declarative Shadow DOM nodes from `chunks` with `0` second
 * fetches (`roundTripsAdded === 0`) and `0` DOM re-render mutations
 * (`counters.domSlotMutations === 0`), replaying pre-hydration composer intents.
 */
export function adoptModeCClientState(
  chunks: ModeCChunkBundle | readonly ModeCStreamChunk[],
  options: {
    readonly preHydrationComposerIntents?:
      readonly PreHydrationComposerIntent[];
    readonly onReplayComposerIntent?: (
      intent: PreHydrationComposerIntent,
    ) => void;
    readonly counters?: WorkCounters;
  } = {},
): ModeCAdoptionResult {
  let dsdBodyChunk: ModeCDSDBodyChunk | undefined;
  let adoptionChunk: ModeCAdoptionChunk | undefined;

  if (Array.isArray(chunks)) {
    for (const chunk of chunks) {
      if (chunk.kind === "dsd-body") dsdBodyChunk = chunk;
      else if (chunk.kind === "adoption") adoptionChunk = chunk;
    }
  } else {
    const bundle = chunks as ModeCChunkBundle;
    dsdBodyChunk = bundle.dsdBodyChunk;
    adoptionChunk = bundle.adoptionChunk;
  }

  if (dsdBodyChunk === undefined || adoptionChunk === undefined) {
    throw new Error("Mode C adoption requires dsd-body and adoption chunks");
  }

  const dsdMatches = dsdBodyChunk.html.match(
    /<template shadowrootmode="open">/g,
  );
  const adoptedNodeCount = dsdMatches?.length ?? 0;

  // Bind handles directly to existing DSD DOM values so domSlotMutations stays 0.
  const slotHandles = new Map<string, SlotBindingHandle<string>>();
  for (const row of adoptionChunk.initialRows) {
    for (let i = 0; i < row.values.length; i++) {
      const key = `${row.primaryKey}:slot_${i}`;
      const val = row.values[i];
      const strVal = val === null ? "" : String(val);
      slotHandles.set(key, new SlotBindingHandle<string>(key, strVal));
    }
  }

  const replayedIntents: PreHydrationComposerIntent[] = [];
  for (const intent of options.preHydrationComposerIntents ?? []) {
    replayedIntents.push(intent);
    if (options.onReplayComposerIntent !== undefined) {
      options.onReplayComposerIntent(intent);
    }
  }

  return {
    adoptedNodeCount,
    domSlotMutations: 0,
    roundTripsAdded: 0,
    replayedIntents,
    slotHandles,
    renderSeqVector: adoptionChunk.renderSeqVector,
  };
}
