/**
 * Hybrid DOM slot bridge (`SlotBindingHandle`, `TwoLaneDomScheduler`),
 * §18.4 `CfcTrustedRenderProfile`, keyset `@virtualFor` (`VirtualKeysetWindow`),
 * zero-commit cleared LLM streaming (`ZeroCommitLlmStreamSideband`), and
 * sealed `<cf-iframe>` host (`SealedIframeHost`).
 */

import { deepEqual } from "@commonfabric/js-values/deep-equal";

import {
  type ActorContext,
  type BoundaryProfile,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import type {
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  IntegRecordId,
  SeqNo,
  TupleStore,
  WorkCounters,
} from "../types.ts";

/** Sink class governed by `CfcTrustedRenderProfile` (§18.4). */
export type TrustedSinkClass = "display" | "remote_load" | "text_integrity";

/** Mandatory network-sealing CSP enforced on every `<cf-iframe>` guest. */
export const SEALED_IFRAME_CSP =
  "default-src 'none'; script-src 'unsafe-inline' blob:; style-src 'unsafe-inline'; img-src data: blob:; font-src data: blob:; media-src data: blob:; connect-src 'none'";

/** Default `@virtualFor` viewport size (`K = 50`). */
export const DEFAULT_VIRTUAL_VIEWPORT_SIZE = 50;

/** Default `@virtualFor` symmetric overscan rows (`5` above, `5` below). */
export const DEFAULT_VIRTUAL_OVERSCAN = 5;

/** Default outbound rate-shaping interval (`~1 Hz` per root domain). */
export const DEFAULT_IFRAME_MIN_INTERVAL_MS = 1000;

/** Memoized §18.4 render gate decision. */
export interface RenderGateDecision {
  /** Whether the slot passed both CFC and sink-specific validation. */
  readonly admitted: boolean;

  /** Earliest expiry timestamp (`Infinity` when none). */
  readonly validUntilSec: number;

  /** Refusal reason when `admitted === false`. */
  readonly reason?: string;
}

/** Input describing one template slot evaluated by `CfcTrustedRenderProfile`. */
export interface EvaluateRenderSlotInput {
  /** Stable slot identifier (`rowKey:holeName`). */
  readonly slotKey: string;

  /** Sink class (`display`, `remote_load`, or `text_integrity`). */
  readonly sinkClass: TrustedSinkClass;

  /** Effective slot confidentiality class. */
  readonly confId: ConfClassId;

  /** Effective slot integrity record. */
  readonly integId: IntegRecordId;

  /** Viewer security context. */
  readonly actorContext: ActorContext;

  /** Policy snapshot identifier for memo keying. */
  readonly policyId?: string;

  /** Optional explicit boundary profile overriding `createDisplayBoundaryProfile`. */
  readonly boundary?: BoundaryProfile;

  /** Enclosing `<cf-cfc-authorship>` boundary identifier, if any. */
  readonly authorshipBoundaryId?: string;

  /** Candidate remote URL when `sinkClass === "remote_load"`. */
  readonly remoteUrl?: string;
}

/** Result returned by `CfcTrustedRenderProfile.evaluateSlot()`. */
export interface RenderSlotEvaluation {
  /** Whether the slot may render its value. */
  readonly admitted: boolean;

  /** Whether the slot cache hit the `O(1)` memo table. */
  readonly cacheHit: boolean;

  /** Decision expiry epoch second. */
  readonly validUntilSec: number;

  /** Refusal reason when `admitted === false`. */
  readonly reason?: string;
}

/** Event emitted immediately when a `"redacted"` retraction purges caches. */
export interface RedactedRetractionEvent {
  /** Slot key retracted or redacted. */
  readonly slotKey: string;

  /** Enclosing authorship boundary affected, if registered. */
  readonly authorshipBoundaryId?: string;

  /** Retraction classification. */
  readonly reason: "redacted" | "retracted" | "declassified";
}

/** Configuration options for {@link CfcTrustedRenderProfile}. */
export interface CfcTrustedRenderProfileOptions {
  /** Explicit allowlist of permitted remote origins for `remote_load`. */
  readonly allowedRemoteOrigins?: readonly string[];

  /** Optional predicate approving a `remote_load` URL for `actorContext`. */
  readonly isRemoteUrlAllowed?: (
    url: string,
    actorContext: ActorContext,
  ) => boolean;
}

/**
 * CFC §18.4 `O(1)` memoized render gate tracking per-`<cf-cfc-authorship>`
 * blocked-slot refcounts and firing immediate session/cache purge callbacks on
 * `"redacted"` retractions.
 */
export class CfcTrustedRenderProfile {
  readonly #cfcEngine: SplitCfcEngine;
  readonly #allowedRemoteOrigins: ReadonlySet<string>;
  readonly #isRemoteUrlAllowed?: (
    url: string,
    actorContext: ActorContext,
  ) => boolean;

  // Nested maps keep lookup O(1) without allocating composite key strings on
  // hits: policyId -> sinkClass -> viewerEpoch -> confId -> integId.
  readonly #memo = new Map<
    string,
    Map<
      TrustedSinkClass,
      Map<number, Map<ConfClassId, Map<IntegRecordId, RenderGateDecision>>>
    >
  >();

  readonly #parentBoundary = new Map<string, string | undefined>();
  readonly #blockedRefCounts = new Map<string, number>();
  readonly #blockedSlots = new Map<string, string | undefined>();
  readonly #retractionListeners = new Set<
    (event: RedactedRetractionEvent) => void
  >();

  #memoHits = 0;
  #memoMisses = 0;
  #memoEntries = 0;

  /** Constructs a render profile backed by `cfcEngine`. */
  constructor(
    cfcEngine: SplitCfcEngine,
    options: CfcTrustedRenderProfileOptions = {},
  ) {
    this.#cfcEngine = cfcEngine;
    this.#allowedRemoteOrigins = new Set(options.allowedRemoteOrigins ?? []);
    this.#isRemoteUrlAllowed = options.isRemoteUrlAllowed;
  }

  //
  // Instance members
  //

  /** Diagnostic counters exposed for unit tests verifying `O(1)` memoization. */
  get accessForTestingOnly(): {
    readonly memoHits: number;
    readonly memoMisses: number;
    readonly memoEntries: number;
  } {
    return {
      memoHits: this.#memoHits,
      memoMisses: this.#memoMisses,
      memoEntries: this.#memoEntries,
    };
  }

  /** Registers an authorship boundary and optional parent for upward propagation. */
  registerAuthorshipBoundary(
    boundaryId: string,
    parentBoundaryId?: string,
  ): void {
    this.#parentBoundary.set(boundaryId, parentBoundaryId);
    if (!this.#blockedRefCounts.has(boundaryId)) {
      this.#blockedRefCounts.set(boundaryId, 0);
    }
  }

  /** Returns `true` when `boundaryId` has at least one blocked descendant slot. */
  isAuthorshipRedacted(boundaryId: string): boolean {
    return (this.#blockedRefCounts.get(boundaryId) ?? 0) > 0;
  }

  /** Returns the current blocked-slot refcount for `boundaryId`. */
  blockedRefCount(boundaryId: string): number {
    return this.#blockedRefCounts.get(boundaryId) ?? 0;
  }

  /** Registers a callback invoked immediately on `"redacted"` retractions. */
  onRedactedRetraction(
    listener: (event: RedactedRetractionEvent) => void,
  ): () => void {
    this.#retractionListeners.add(listener);
    return () => {
      this.#retractionListeners.delete(listener);
    };
  }

  /** Clears all memoized render decisions. */
  purgeMemoCache(): void {
    this.#memo.clear();
    this.#memoEntries = 0;
  }

  /**
   * Evaluates a single template slot under §18.4 (`display`, `remote_load`, or
   * `text_integrity`), maintaining blocked-slot refcounts up the enclosing
   * `<cf-cfc-authorship>` tree.
   */
  evaluateSlot(
    input: EvaluateRenderSlotInput,
    counters?: WorkCounters,
  ): RenderSlotEvaluation {
    const policyId = input.policyId ??
      `policy:${input.actorContext.policyEpoch}`;
    const cfcDecision = this.#lookupOrEvalCfc(
      policyId,
      input.sinkClass,
      input.actorContext,
      input.confId,
      input.integId,
      input.boundary,
      counters,
    );

    let admitted = cfcDecision.decision.admitted;
    let reason = cfcDecision.decision.reason;

    if (admitted && input.sinkClass === "remote_load") {
      const urlCheck = this.#checkRemoteUrl(
        input.remoteUrl,
        input.actorContext,
      );
      if (!urlCheck.admitted) {
        admitted = false;
        reason = urlCheck.reason;
      }
    }

    this.#updateBlockedRefCount(
      input.slotKey,
      input.authorshipBoundaryId,
      !admitted,
    );

    return {
      admitted,
      cacheHit: cfcDecision.cacheHit,
      validUntilSec: cfcDecision.decision.validUntilSec,
      ...(reason !== undefined ? { reason } : {}),
    };
  }

  /**
   * Retracts or declassifies `slotKey`, decrementing enclosing authorship
   * refcounts and invoking registered cache/session purge listeners immediately
   * when `reason === "redacted"`.
   */
  retractSlot(
    slotKey: string,
    reason: "redacted" | "retracted" | "declassified" = "redacted",
  ): void {
    const hadBlocked = this.#blockedSlots.has(slotKey);
    const boundaryId = this.#blockedSlots.get(slotKey);
    if (hadBlocked) {
      this.#blockedSlots.delete(slotKey);
      if (boundaryId !== undefined) {
        this.#adjustAncestorRefCount(boundaryId, -1);
      }
    }
    if (reason === "redacted") {
      this.purgeMemoCache();
      const event: RedactedRetractionEvent = {
        slotKey,
        ...(boundaryId !== undefined
          ? { authorshipBoundaryId: boundaryId }
          : {}),
        reason,
      };
      for (const listener of this.#retractionListeners) {
        listener(event);
      }
    }
  }

  /** Helper checking `O(1)` nested memo table before delegating to `SplitCfcEngine`. */
  #lookupOrEvalCfc(
    policyId: string,
    sinkClass: TrustedSinkClass,
    actorContext: ActorContext,
    confId: ConfClassId,
    integId: IntegRecordId,
    boundaryOverride: BoundaryProfile | undefined,
    counters?: WorkCounters,
  ): { readonly decision: RenderGateDecision; readonly cacheHit: boolean } {
    const bySink = this.#memo.get(policyId);
    const byEpoch = bySink?.get(sinkClass);
    const byConf = byEpoch?.get(actorContext.viewerEpoch);
    const byInteg = byConf?.get(confId);
    const cached = byInteg?.get(integId);
    if (
      cached !== undefined &&
      boundaryOverride === undefined &&
      actorContext.nowSec <= cached.validUntilSec
    ) {
      this.#memoHits += 1;
      return { decision: cached, cacheHit: true };
    }

    this.#memoMisses += 1;
    const boundary = boundaryOverride ??
      this.#cfcEngine.createDisplayBoundaryProfile(
        actorContext.viewerPrincipal,
        sinkClass,
      );
    const result = this.#cfcEngine.checkBoundary(
      {
        exchangedConfId: confId,
        derivedIntegId: integId,
        boundary,
        actorContext,
      },
      counters,
    );
    const decision: RenderGateDecision = {
      admitted: result.permitted,
      validUntilSec: result.validUntilSec,
      ...(result.reason !== undefined ? { reason: result.reason } : {}),
    };
    if (
      boundaryOverride === undefined &&
      !result.consumedSingleUseGrant &&
      !result.usedValueRefDischarge
    ) {
      this.#storeMemo(
        policyId,
        sinkClass,
        actorContext.viewerEpoch,
        confId,
        integId,
        decision,
      );
    }
    return { decision, cacheHit: false };
  }

  /** Helper storing one memo decision under the 5-tuple key. */
  #storeMemo(
    policyId: string,
    sinkClass: TrustedSinkClass,
    viewerEpoch: number,
    confId: ConfClassId,
    integId: IntegRecordId,
    decision: RenderGateDecision,
  ): void {
    let bySink = this.#memo.get(policyId);
    if (bySink === undefined) {
      bySink = new Map();
      this.#memo.set(policyId, bySink);
    }
    let byEpoch = bySink.get(sinkClass);
    if (byEpoch === undefined) {
      byEpoch = new Map();
      bySink.set(sinkClass, byEpoch);
    }
    let byConf = byEpoch.get(viewerEpoch);
    if (byConf === undefined) {
      byConf = new Map();
      byEpoch.set(viewerEpoch, byConf);
    }
    let byInteg = byConf.get(confId);
    if (byInteg === undefined) {
      byInteg = new Map();
      byConf.set(confId, byInteg);
    }
    if (!byInteg.has(integId)) {
      this.#memoEntries += 1;
    }
    byInteg.set(integId, decision);
  }

  /** Helper validating `remote_load` URLs fail-closed against origin allowlists. */
  #checkRemoteUrl(
    remoteUrl: string | undefined,
    actorContext: ActorContext,
  ): { readonly admitted: boolean; readonly reason?: string } {
    if (remoteUrl === undefined || remoteUrl.length === 0) {
      return { admitted: true };
    }
    if (
      remoteUrl.startsWith("data:") ||
      remoteUrl.startsWith("blob:") ||
      remoteUrl.startsWith("/")
    ) {
      return { admitted: true };
    }
    if (this.#isRemoteUrlAllowed !== undefined) {
      return this.#isRemoteUrlAllowed(remoteUrl, actorContext)
        ? { admitted: true }
        : {
          admitted: false,
          reason: `remote_load URL denied by policy: ${remoteUrl}`,
        };
    }
    let origin: string;
    try {
      origin = new URL(remoteUrl).origin;
    } catch {
      return {
        admitted: false,
        reason: `malformed remote_load URL: ${remoteUrl}`,
      };
    }
    if (this.#allowedRemoteOrigins.has(origin)) {
      return { admitted: true };
    }
    return {
      admitted: false,
      reason: `unpermitted remote_load origin ${origin}`,
    };
  }

  /** Helper updating blocked-slot membership and ancestor boundary refcounts. */
  #updateBlockedRefCount(
    slotKey: string,
    boundaryId: string | undefined,
    isBlocked: boolean,
  ): void {
    const wasBlocked = this.#blockedSlots.has(slotKey);
    const prevBoundary = this.#blockedSlots.get(slotKey);

    if (wasBlocked && !isBlocked) {
      this.#blockedSlots.delete(slotKey);
      if (prevBoundary !== undefined) {
        this.#adjustAncestorRefCount(prevBoundary, -1);
      }
      return;
    }

    if (!wasBlocked && isBlocked) {
      this.#blockedSlots.set(slotKey, boundaryId);
      if (boundaryId !== undefined) {
        this.#adjustAncestorRefCount(boundaryId, 1);
      }
      return;
    }

    if (wasBlocked && isBlocked && prevBoundary !== boundaryId) {
      if (prevBoundary !== undefined) {
        this.#adjustAncestorRefCount(prevBoundary, -1);
      }
      this.#blockedSlots.set(slotKey, boundaryId);
      if (boundaryId !== undefined) {
        this.#adjustAncestorRefCount(boundaryId, 1);
      }
    }
  }

  /** Helper propagating a refcount delta up the `<cf-cfc-authorship>` chain. */
  #adjustAncestorRefCount(startBoundaryId: string, delta: number): void {
    let cur: string | undefined = startBoundaryId;
    const visited = new Set<string>();
    while (cur !== undefined && !visited.has(cur)) {
      visited.add(cur);
      const prev = this.#blockedRefCounts.get(cur) ?? 0;
      const next = Math.max(0, prev + delta);
      this.#blockedRefCounts.set(cur, next);
      cur = this.#parentBoundary.get(cur);
    }
  }
}

/** Configuration options for {@link SlotBindingHandle}. */
export interface SlotBindingOptions<T> {
  /** Custom equality predicate deciding whether a DOM mutation occurred. */
  readonly equals?: (a: T, b: T) => boolean;

  /**
   * Reconciler invoked on `endComposition()` when a remote server delta
   * arrived while the user was actively composing via IME.
   */
  readonly reconcileOnCompositionEnd?: (
    localComposedValue: T,
    bufferedRemoteValue: T,
    localEditedDuringComposition: boolean,
  ) => T;

  /** DOM sink callback fired only when the bound DOM value actually changes. */
  readonly onDomWrite?: (nextValue: T) => void;
}

/**
 * Synchronous in-process slot binding handle for Lit `cf-*` inputs and editors
 * with IME composition wipe protection and strict changed-slot DOM counting.
 */
export class SlotBindingHandle<T> {
  readonly #slotKey: string;
  readonly #equals: (a: T, b: T) => boolean;
  readonly #reconcileOnCompositionEnd: (
    localComposedValue: T,
    bufferedRemoteValue: T,
    localEditedDuringComposition: boolean,
  ) => T;
  readonly #onDomWrite?: (nextValue: T) => void;

  #value: T;
  #domValue: T;
  #isComposing = false;
  #localEditedDuringComposition = false;
  #hasBufferedRemote = false;
  #bufferedRemoteValue: T | undefined;
  #domWriteCount = 0;

  /** Constructs a binding handle initialized with `initialValue`. */
  constructor(
    slotKey: string,
    initialValue: T,
    options: SlotBindingOptions<T> = {},
  ) {
    this.#slotKey = slotKey;
    this.#value = initialValue;
    this.#domValue = initialValue;
    this.#equals = options.equals ?? ((a, b) => deepEqual(a, b));
    this.#reconcileOnCompositionEnd = options.reconcileOnCompositionEnd ??
      ((local, remote, edited) => (edited ? local : remote));
    this.#onDomWrite = options.onDomWrite;
  }

  //
  // Instance members
  //

  /** Bound slot identifier. */
  get slotKey(): string {
    return this.#slotKey;
  }

  /** Current logical slot value. */
  get value(): T {
    return this.#value;
  }

  /** Value currently reflected in the DOM node. */
  get domValue(): T {
    return this.#domValue;
  }

  /** Whether an IME composition session is active on this input. */
  get isComposing(): boolean {
    return this.#isComposing;
  }

  /** Whether a remote server update is buffered behind an active composition. */
  get hasBufferedRemote(): boolean {
    return this.#hasBufferedRemote;
  }

  /** Latest buffered remote value, if any. */
  get bufferedRemoteValue(): T | undefined {
    return this.#bufferedRemoteValue;
  }

  /** Total DOM mutations committed by this handle. */
  get domWriteCount(): number {
    return this.#domWriteCount;
  }

  /** Marks the start of an IME composition (`compositionstart`). */
  beginComposition(): void {
    this.#isComposing = true;
    this.#localEditedDuringComposition = false;
  }

  /** Applies an in-progress local IME composition update without leaving IME. */
  updateCompositionInput(nextValue: T, counters?: WorkCounters): boolean {
    this.#localEditedDuringComposition = true;
    return this.#writeDom(nextValue, counters);
  }

  /**
   * Ends IME composition (`compositionend`) and cleanly reconciles any remote
   * updates buffered while composing.
   */
  endComposition(finalComposedValue?: T, counters?: WorkCounters): T {
    if (finalComposedValue !== undefined) {
      this.#value = finalComposedValue;
      this.#localEditedDuringComposition = true;
    }
    this.#isComposing = false;

    let resolved = this.#value;
    if (this.#hasBufferedRemote) {
      resolved = this.#reconcileOnCompositionEnd(
        this.#value,
        this.#bufferedRemoteValue as T,
        this.#localEditedDuringComposition,
      );
      this.#hasBufferedRemote = false;
      this.#bufferedRemoteValue = undefined;
    }
    this.#localEditedDuringComposition = false;
    this.#writeDom(resolved, counters);
    return this.#domValue;
  }

  /** Synchronously applies a local user gesture update (`0` frame delay). */
  applyLocalGesture(nextValue: T, counters?: WorkCounters): boolean {
    return this.#writeDom(nextValue, counters);
  }

  /**
   * Applies a remote delta if not currently composing; buffers without
   * clobbering the active composition when `isComposing === true`.
   */
  applyRemoteDelta(
    nextValue: T,
    counters?: WorkCounters,
  ): { readonly appliedToDom: boolean; readonly buffered: boolean } {
    if (this.#isComposing) {
      this.#bufferedRemoteValue = nextValue;
      this.#hasBufferedRemote = true;
      return { appliedToDom: false, buffered: true };
    }
    const mutated = this.#writeDom(nextValue, counters);
    return { appliedToDom: mutated, buffered: false };
  }

  /** Helper committing `nextValue` to the DOM only when it differs. */
  #writeDom(nextValue: T, counters?: WorkCounters): boolean {
    this.#value = nextValue;
    if (this.#equals(this.#domValue, nextValue)) {
      return false;
    }
    this.#domValue = nextValue;
    this.#domWriteCount += 1;
    if (counters !== undefined) {
      counters.domSlotMutations += 1;
    }
    if (this.#onDomWrite !== undefined) {
      this.#onDomWrite(nextValue);
    }
    return true;
  }
}

interface PendingRemoteWrite {
  readonly apply: (counters?: WorkCounters) => boolean;
  readonly counters?: WorkCounters;
}

/**
 * Two-lane DOM scheduler flushing local gestures synchronously (`0` delay)
 * while coalescing remote deltas onto animation-frame batches.
 */
export class TwoLaneDomScheduler {
  readonly #pendingRemote = new Map<string, PendingRemoteWrite>();

  //
  // Instance members
  //

  /** Number of distinct slots waiting in the animation-frame remote batch. */
  get pendingRemoteCount(): number {
    return this.#pendingRemote.size;
  }

  /**
   * Flushes a local user gesture synchronously (`0` ms delay), incrementing
   * `counters.domSlotMutations` only when the bound value changes.
   */
  scheduleLocalGestureUpdate<T>(
    handle: SlotBindingHandle<T>,
    value: T,
    counters?: WorkCounters,
  ): boolean {
    // Supersede any stale remote delta queued for the same slot.
    this.#pendingRemote.delete(handle.slotKey);
    return handle.applyLocalGesture(value, counters);
  }

  /** Coalesces a remote delta onto the next animation-frame flush batch. */
  scheduleRemoteDeltaUpdate<T>(
    handle: SlotBindingHandle<T>,
    value: T,
    counters?: WorkCounters,
  ): void {
    this.#pendingRemote.set(handle.slotKey, {
      apply: (flushCounters) =>
        handle.applyRemoteDelta(value, flushCounters ?? counters).appliedToDom,
      counters,
    });
  }

  /**
   * Flushes all coalesced remote updates and returns the count of DOM slots
   * whose bound value actually mutated.
   */
  flushAnimationFrame(counters?: WorkCounters): number {
    if (this.#pendingRemote.size === 0) {
      return 0;
    }
    const batch = [...this.#pendingRemote.values()];
    this.#pendingRemote.clear();
    let mutatedCount = 0;
    for (const entry of batch) {
      if (entry.apply(counters ?? entry.counters)) {
        mutatedCount += 1;
      }
    }
    return mutatedCount;
  }
}

/** Configuration options for {@link VirtualKeysetWindow}. */
export interface VirtualKeysetWindowOptions<Row> {
  /** Number of visible viewport rows (`50` default). */
  readonly viewportSize?: number;

  /** Extra rows mounted above and below the viewport (`5` default). */
  readonly overscan?: number;

  /** Primary-key extractor for keyset pagination and diffing. */
  readonly getKey?: (row: Row, index: number) => string;
}

/** Immutable snapshot of mounted DOM rows inside a `@virtualFor` viewport. */
export interface VirtualWindowSnapshot<Row> {
  /** Total items in the underlying ordered dataset (`N`). */
  readonly totalItems: number;

  /** Inclusive start index of the mounted window. */
  readonly startIndex: number;

  /** Exclusive end index of the mounted window. */
  readonly endIndex: number;

  /** Mounted rows (`mountedRows.length <= viewportSize + 2 * overscan`). */
  readonly mountedRows: readonly Row[];

  /** Mounted DOM row count (`mountedRows.length`). */
  readonly mountedCount: number;

  /** Configured viewport size. */
  readonly viewportSize: number;

  /** Configured symmetric overscan count. */
  readonly overscan: number;
}

/**
 * Keyset-paginated `@virtualFor` viewport window keeping mounted DOM row count
 * bounded by `viewportSize + 2 * overscan` (`<= 60`) for arbitrary `N`.
 */
export class VirtualKeysetWindow<Row> {
  readonly #viewportSize: number;
  readonly #overscan: number;
  readonly #getKey: (row: Row, index: number) => string;

  #items: readonly Row[] = [];
  #keyToIndex = new Map<string, number>();
  #mountedKeys: string[] = [];
  #startIndex = 0;
  #endIndex = 0;

  /** Constructs a `@virtualFor` window with bounded viewport and overscan. */
  constructor(options: VirtualKeysetWindowOptions<Row> = {}) {
    const viewportSize = options.viewportSize ?? DEFAULT_VIRTUAL_VIEWPORT_SIZE;
    const overscan = options.overscan ?? DEFAULT_VIRTUAL_OVERSCAN;
    if (!Number.isInteger(viewportSize) || viewportSize < 1) {
      throw new RangeError(`viewportSize must be >= 1, got ${viewportSize}`);
    }
    if (!Number.isInteger(overscan) || overscan < 0) {
      throw new RangeError(`overscan must be >= 0, got ${overscan}`);
    }
    this.#viewportSize = viewportSize;
    this.#overscan = overscan;
    this.#getKey = options.getKey ?? ((_row, index) => String(index));
  }

  //
  // Instance members
  //

  /** Replaces the backing ordered dataset and updates keyset lookup. */
  setItems(items: readonly Row[], counters?: WorkCounters): void {
    this.#items = items;
    this.#keyToIndex.clear();
    for (let i = 0; i < items.length; i++) {
      this.#keyToIndex.set(this.#getKey(items[i], i), i);
    }
    this.scrollToIndex(this.#startIndex, counters);
  }

  /** Moves the viewport to start near `anchorIndex` and reconciles mounted DOM. */
  scrollToIndex(
    anchorIndex: number,
    counters?: WorkCounters,
  ): VirtualWindowSnapshot<Row> {
    const total = this.#items.length;
    if (total === 0) {
      const removed = this.#mountedKeys.length;
      this.#mountedKeys = [];
      this.#startIndex = 0;
      this.#endIndex = 0;
      if (counters !== undefined) {
        counters.domSlotMutations += removed;
      }
      return this.currentSnapshot();
    }

    const clampedAnchor = Math.max(0, Math.min(anchorIndex, total - 1));
    const maxMounted = this.#viewportSize + 2 * this.#overscan;
    const windowStart = Math.max(0, clampedAnchor - this.#overscan);
    const windowEnd = Math.min(total, windowStart + maxMounted);
    const adjustedStart = Math.max(
      0,
      Math.min(windowStart, Math.max(0, windowEnd - maxMounted)),
    );

    const nextKeys: string[] = [];
    for (let i = adjustedStart; i < windowEnd; i++) {
      nextKeys.push(this.#getKey(this.#items[i], i));
    }

    if (counters !== undefined) {
      const prevSet = new Set(this.#mountedKeys);
      const nextSet = new Set(nextKeys);
      let diff = 0;
      for (const k of nextSet) {
        if (!prevSet.has(k)) diff += 1;
      }
      for (const k of prevSet) {
        if (!nextSet.has(k)) diff += 1;
      }
      counters.domSlotMutations += diff;
      counters.rowsVisited += nextKeys.length;
    }

    this.#mountedKeys = nextKeys;
    this.#startIndex = adjustedStart;
    this.#endIndex = windowEnd;
    return this.currentSnapshot();
  }

  /** Keyset-seeks the viewport so `anchorKey` sits at the viewport top. */
  seekByKey(
    anchorKey: string,
    counters?: WorkCounters,
  ): VirtualWindowSnapshot<Row> {
    const idx = this.#keyToIndex.get(anchorKey);
    if (idx === undefined) {
      throw new Error(`Unknown keyset cursor ${anchorKey}`);
    }
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    return this.scrollToIndex(idx, counters);
  }

  /** Keyset-paginates immediately after `afterKey` without `OFFSET`. */
  pageAfter(
    afterKey: string,
    counters?: WorkCounters,
  ): VirtualWindowSnapshot<Row> {
    const idx = this.#keyToIndex.get(afterKey);
    if (idx === undefined) {
      throw new Error(`Unknown keyset cursor ${afterKey}`);
    }
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    return this.scrollToIndex(idx + 1, counters);
  }

  /** Returns the current bounded viewport snapshot. */
  currentSnapshot(): VirtualWindowSnapshot<Row> {
    const mountedRows = this.#items.slice(this.#startIndex, this.#endIndex);
    return {
      totalItems: this.#items.length,
      startIndex: this.#startIndex,
      endIndex: this.#endIndex,
      mountedRows,
      mountedCount: mountedRows.length,
      viewportSize: this.#viewportSize,
      overscan: this.#overscan,
    };
  }
}

/** Input describing a zero-commit cleared LLM stream (§8.17.3). */
export interface StartLlmStreamInput {
  /** Unique stream identifier. */
  readonly streamId: string;

  /** Confidentiality class bounding which viewers may observe tokens. */
  readonly observationCeilingConfId: ConfClassId;

  /** Integrity record carried by the stream request. */
  readonly requestIntegId?: IntegRecordId;
}

/** Pattern-visible status of an in-flight or settled LLM stream. */
export interface LlmPatternState {
  /** Stream identifier. */
  readonly streamId: string;

  /** Lifecycle status (`"pending"` during streaming, then `"settled"`). */
  readonly status: "pending" | "settled" | "aborted";

  /** Durable commit sequence assigned by `settleToStore()`. */
  readonly committedSeq?: SeqNo;
}

/** Token chunk pushed to cleared subscribers over the sideband. */
export interface LlmStreamTokenEvent {
  /** Stream identifier. */
  readonly streamId: string;

  /** Zero-based token chunk sequence number. */
  readonly tokenIndex: number;

  /** Incremental UTF-8 token delta. */
  readonly deltaText: string;
}

interface InternalLlmStream {
  readonly streamId: string;
  readonly observationCeilingConfId: ConfClassId;
  readonly requestIntegId: IntegRecordId;
  status: "pending" | "settled" | "aborted";
  tokenIndex: number;
  readonly chunks: string[];
  readonly subscribers: Map<string, (event: LlmStreamTokenEvent) => void>;
  committedSeq?: SeqNo;
}

/**
 * Zero-commit cleared LLM stream sideband delivering 60 fps tokens to cleared
 * viewers (`0` tokens to uncleared viewers) with `0` WAL writes until
 * `settleToStore()`.
 */
export class ZeroCommitLlmStreamSideband {
  readonly #cfcEngine: SplitCfcEngine;
  readonly #streams = new Map<string, InternalLlmStream>();

  /** Constructs a sideband gated by `cfcEngine`. */
  constructor(cfcEngine: SplitCfcEngine) {
    this.#cfcEngine = cfcEngine;
  }

  //
  // Instance members
  //

  /** Opens a stream whose pattern state stays `{ status: "pending" }`. */
  startStream(input: StartLlmStreamInput): LlmPatternState {
    if (this.#streams.has(input.streamId)) {
      throw new Error(`Duplicate LLM streamId ${input.streamId}`);
    }
    this.#streams.set(input.streamId, {
      streamId: input.streamId,
      observationCeilingConfId: input.observationCeilingConfId,
      requestIntegId: input.requestIntegId ?? EMPTY_INTEG_ID,
      status: "pending",
      tokenIndex: 0,
      chunks: [],
      subscribers: new Map(),
    });
    return this.getPatternState(input.streamId);
  }

  /**
   * Subscribes `sessionId` if `SplitCfcEngine.checkBoundary()` clears the
   * request's `observationCeilingConfId` (§8.17.3). Returns `false` and delivers
   * `0` tokens to uncleared viewers.
   */
  subscribeViewer(
    streamId: string,
    sessionId: string,
    actorContext: ActorContext,
    onToken: (event: LlmStreamTokenEvent) => void,
    boundaryOverride?: BoundaryProfile,
    counters?: WorkCounters,
  ): boolean {
    const stream = this.#requireStream(streamId);
    const boundary = boundaryOverride ??
      this.#cfcEngine.createDisplayBoundaryProfile(
        actorContext.viewerPrincipal,
        "display",
      );
    const check = this.#cfcEngine.checkBoundary(
      {
        exchangedConfId: stream.observationCeilingConfId,
        derivedIntegId: stream.requestIntegId,
        boundary,
        actorContext,
      },
      counters,
    );
    if (!check.permitted) {
      return false;
    }
    stream.subscribers.set(sessionId, onToken);
    return true;
  }

  /** Unsubscribes `sessionId` from `streamId`. */
  unsubscribeViewer(streamId: string, sessionId: string): void {
    this.#requireStream(streamId).subscribers.delete(sessionId);
  }

  /**
   * Pushes one token delta to cleared subscribers (`0` WAL writes, pattern
   * state remains `"pending"`).
   */
  pushToken(
    streamId: string,
    deltaText: string,
  ): { readonly deliveredToSessions: number } {
    const stream = this.#requireStream(streamId);
    if (stream.status !== "pending") {
      throw new Error(
        `Cannot push token to ${stream.status} stream ${streamId}`,
      );
    }
    const event: LlmStreamTokenEvent = {
      streamId,
      tokenIndex: stream.tokenIndex,
      deltaText,
    };
    stream.tokenIndex += 1;
    stream.chunks.push(deltaText);
    for (const listener of stream.subscribers.values()) {
      listener(event);
    }
    return { deliveredToSessions: stream.subscribers.size };
  }

  /** Returns the pattern-visible status (`{ status: "pending" }` while active). */
  getPatternState(streamId: string): LlmPatternState {
    const stream = this.#requireStream(streamId);
    return {
      streamId: stream.streamId,
      status: stream.status,
      ...(stream.committedSeq !== undefined
        ? { committedSeq: stream.committedSeq }
        : {}),
    };
  }

  /** Aborts an in-flight stream without writing a durable WAL record. */
  abortStream(streamId: string): LlmPatternState {
    const stream = this.#requireStream(streamId);
    if (stream.status === "pending") {
      stream.status = "aborted";
      stream.subscribers.clear();
    }
    return this.getPatternState(streamId);
  }

  /**
   * Performs the single durable `TupleStore.commitWave()` call settling the
   * accumulated streamed output (`1` WAL batch record).
   */
  settleToStore(
    streamId: string,
    store: TupleStore,
    buildCommitWave: (fullText: string, streamId: string) => CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult {
    const stream = this.#requireStream(streamId);
    if (stream.status !== "pending") {
      throw new Error(`Cannot settle ${stream.status} stream ${streamId}`);
    }
    const fullText = stream.chunks.join("");
    const wave = buildCommitWave(fullText, streamId);
    const result = store.commitWave(wave, counters);
    stream.status = "settled";
    stream.committedSeq = result.committedSeq;
    stream.subscribers.clear();
    return result;
  }

  /** Helper returning `InternalLlmStream` or throwing on unknown `streamId`. */
  #requireStream(streamId: string): InternalLlmStream {
    const stream = this.#streams.get(streamId);
    if (stream === undefined) {
      throw new Error(`Unknown LLM stream ${streamId}`);
    }
    return stream;
  }
}

/** Error thrown when `<cf-iframe>` attempts to mount inside `<TrustedSurface>`. */
export class SealedIframeMountError extends Error {
  /** Constructs an instance describing the forbidden nested mount. */
  constructor(message: string) {
    super(message);
    this.name = "SealedIframeMountError";
  }
}

/** Configuration options for {@link SealedIframeHost}. */
export interface SealedIframeHostOptions {
  /** Host instance identifier. */
  readonly iframeId: string;

  /** CFC engine providing `ConfClassInterner` for monotone PC tracking. */
  readonly cfcEngine: SplitCfcEngine;

  /** Whether the mount point sits inside a `<TrustedSurface>` (forbidden). */
  readonly insideTrustedSurface?: boolean;

  /** Minimum interval in milliseconds per root domain (`1000` default). */
  readonly minIntervalMs?: number;

  /** Optional clock provider returning monotonic milliseconds. */
  readonly nowMs?: () => number;
}

/** Result returned from gated `<cf-iframe>` outbound operations. */
export type SealedIframeEgressVerdict =
  | { readonly permitted: true; readonly generation: number }
  | {
    readonly permitted: false;
    readonly reason: string;
    readonly rateLimited: boolean;
    readonly generation: number;
  };

/**
 * Sealed `<cf-iframe>` host enforcing mandatory network-sealing CSP, rejecting
 * `<TrustedSurface>` nesting, tracking monotone `iframePcConfId` across rows,
 * SQLite projections, and `MessagePort` frames, gating `MessagePort`, bridged
 * SQLite, and `ephemeralRoom` presence broadcasts, and shaping outbound
 * pattern events to `~1 Hz` per root domain.
 */
export class SealedIframeHost {
  readonly #iframeId: string;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #minIntervalMs: number;
  readonly #nowMs: () => number;
  readonly #lastEmitByDomain = new Map<string, number>();

  #generation = 1;
  #iframePcConfId: ConfClassId = PUBLIC_CONF_ID;

  /**
   * Constructs a sealed `<cf-iframe>` host, throwing immediately if
   * `insideTrustedSurface === true`.
   */
  constructor(options: SealedIframeHostOptions) {
    if (options.insideTrustedSurface === true) {
      throw new SealedIframeMountError(
        `<cf-iframe> (${options.iframeId}) cannot mount inside <TrustedSurface>`,
      );
    }
    this.#iframeId = options.iframeId;
    this.#cfcEngine = options.cfcEngine;
    this.#minIntervalMs = options.minIntervalMs ??
      DEFAULT_IFRAME_MIN_INTERVAL_MS;
    this.#nowMs = options.nowMs ?? (() => performance.now());
  }

  //
  // Instance members
  //

  /** Host identifier. */
  get iframeId(): string {
    return this.#iframeId;
  }

  /** Mandatory network-sealing CSP applied to the iframe document. */
  get cspHeader(): string {
    return SEALED_IFRAME_CSP;
  }

  /** Current guest reload generation (incremented on ACL tightening). */
  get generation(): number {
    return this.#generation;
  }

  /** Monotone program-counter confidentiality joined across delivered inputs. */
  get iframePcConfId(): ConfClassId {
    return this.#iframePcConfId;
  }

  /** Records a row delivered into the guest and joins its `confId` into PC. */
  deliverRow(confId: ConfClassId, counters?: WorkCounters): ConfClassId {
    this.#iframePcConfId = this.#cfcEngine.confInterner.joinConf(
      this.#iframePcConfId,
      confId,
      counters,
    );
    return this.#iframePcConfId;
  }

  /** Records a bridged SQLite projection delivered into the guest. */
  deliverSqliteProjection(
    confId: ConfClassId,
    counters?: WorkCounters,
  ): ConfClassId {
    return this.deliverRow(confId, counters);
  }

  /** Records an inbound `MessagePort` frame delivered into the guest. */
  deliverMessagePortFrame(
    confId: ConfClassId,
    counters?: WorkCounters,
  ): ConfClassId {
    return this.deliverRow(confId, counters);
  }

  /**
   * Gates an outbound guest -> pattern `MessagePort` event against
   * `canFlowStructural(iframePcConfId, targetCeilingConfId)` and `~1 Hz`
   * per-root-domain rate shaping.
   */
  sendMessagePortEvent(input: {
    readonly rootDomain: string;
    readonly targetCeilingConfId: ConfClassId;
    readonly nowSec?: number;
    readonly nowMs?: number;
    readonly counters?: WorkCounters;
  }): SealedIframeEgressVerdict {
    const flowCheck = this.#checkOutflow(
      "MessagePort",
      input.targetCeilingConfId,
      input.nowSec,
      input.counters,
    );
    if (!flowCheck.permitted) {
      return flowCheck;
    }

    const nowMs = input.nowMs ?? this.#nowMs();
    const lastMs = this.#lastEmitByDomain.get(input.rootDomain);
    if (lastMs !== undefined && nowMs - lastMs < this.#minIntervalMs) {
      return {
        permitted: false,
        reason: `rate limit exceeded for domain ${input.rootDomain}`,
        rateLimited: true,
        generation: this.#generation,
      };
    }
    this.#lastEmitByDomain.set(input.rootDomain, nowMs);
    return { permitted: true, generation: this.#generation };
  }

  /**
   * Gates an outbound bridged SQLite write against
   * `canFlowStructural(iframePcConfId, targetCeilingConfId)`.
   */
  writeBridgedSqlite(input: {
    readonly targetCeilingConfId: ConfClassId;
    readonly nowSec?: number;
    readonly counters?: WorkCounters;
  }): SealedIframeEgressVerdict {
    return this.#checkOutflow(
      "bridged SQLite write",
      input.targetCeilingConfId,
      input.nowSec,
      input.counters,
    );
  }

  /**
   * Gates an outbound `ephemeralRoom` presence broadcast against
   * `canFlowStructural(iframePcConfId, targetCeilingConfId)`.
   */
  broadcastEphemeralPresence(input: {
    readonly targetCeilingConfId: ConfClassId;
    readonly nowSec?: number;
    readonly counters?: WorkCounters;
  }): SealedIframeEgressVerdict {
    return this.#checkOutflow(
      "ephemeralRoom presence",
      input.targetCeilingConfId,
      input.nowSec,
      input.counters,
    );
  }

  /**
   * Reloads the guest when ACLs tighten, incrementing `generation`, resetting
   * `iframePcConfId`, and re-seeding only `newlyAdmittedConfIds`.
   */
  reloadOnAclTightened(
    newlyAdmittedConfIds: readonly ConfClassId[] = [],
    counters?: WorkCounters,
  ): number {
    this.#generation += 1;
    this.#iframePcConfId = PUBLIC_CONF_ID;
    this.#lastEmitByDomain.clear();
    for (const confId of newlyAdmittedConfIds) {
      this.deliverRow(confId, counters);
    }
    return this.#generation;
  }

  /** Helper checking structural flow from `iframePcConfId` to target ceiling. */
  #checkOutflow(
    channelName: string,
    targetCeilingConfId: ConfClassId,
    nowSec?: number,
    counters?: WorkCounters,
  ): SealedIframeEgressVerdict {
    const allowed = this.#cfcEngine.confInterner.canFlowStructural(
      this.#iframePcConfId,
      targetCeilingConfId,
      nowSec,
      counters,
    );
    if (!allowed) {
      return {
        permitted: false,
        reason:
          `blocked ${channelName}: iframePcConfId=${this.#iframePcConfId} exceeds targetCeiling=${targetCeilingConfId}`,
        rateLimited: false,
        generation: this.#generation,
      };
    }
    return { permitted: true, generation: this.#generation };
  }
}
