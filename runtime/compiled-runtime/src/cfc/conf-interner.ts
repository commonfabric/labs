/**
 * Low-cardinality confidentiality CNF interning (`ConfClassInterner`) and
 * per-space `ExpiryTimerWheel` over `(relationId, primaryKey, slotId)` slot
 * deadlines.
 *
 * `ConfClassInterner` preserves the CFC §4.4.5 non-absorption invariant:
 * syntactically identical clauses and alternatives coalesce via
 * `@commonfabric/runner/cfc`, while semantically related clauses such as
 * `[Expires(t1), Expires(t2)]` or `[A, A ∨ B]` stay distinct so selective
 * exchange rules match verbatim.
 */

import {
  CFC_ATOM_TYPE,
  type CfcAtom,
  type CfcJsonValue,
} from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  canonicalizeCfcLabel,
  cfcCanonicalClauseDigest,
  type CfcConfClause,
  type CfcFieldCommitment,
  clauseAlternatives,
  clausesEqual,
  clauseSubsumes,
  commitCfcFieldValue,
  type IFCLabel,
  normalizeClause,
  transformCfcLabelForCrossSpacePersist,
} from "@commonfabric/runner/cfc";
import { clauseBearsReadFailedMarker } from "@commonfabric/runner/cfc/observation";
import { utf8Compare } from "@commonfabric/text/utf8";

import type {
  ConfClassId,
  RelationId,
  SlotId,
  WorkCounters,
} from "../types.ts";

/** Public (empty confidentiality clause set) `ConfClassId`. */
export const PUBLIC_CONF_ID: ConfClassId = 0;

/**
 * Atom type emitted by `redactForCrossSpace(..., "reference")` for §4.6.4.1
 * opaque back-references.
 */
export const CROSS_SPACE_REFERENCE_ATOM_TYPE =
  "https://commonfabric.org/cfc/atom/CrossSpaceReference" as const;

/**
 * Synthetic disjunctive alternative emitted in Stage 1 (`observeSlot`) when a
 * location-scoped exchange rule depends on viewer-relative `Concept(C)` trust
 * over a concrete integrity atom `I` under `homePolicyId` (CFC §4.8.9).
 */
export interface TrustGateAlternative {
  /** Discriminant distinguishing `TrustGate` alternatives from plain atoms. */
  readonly kind: "TrustGate";

  /** Concrete carried integrity atom observed at the source slot. */
  readonly atom: CfcAtom;

  /** Target concept URI checked against the viewer's `TrustResolver`. */
  readonly concept: string;

  /** Policy record identifier authorizing the conditional exchange. */
  readonly homePolicyId: string;

  /** Instantiated alternatives added when the rule adds rather than drops. */
  readonly addAlternatives?: readonly CfcConfClause[];
}

/** Disjunctive clause admitting `TrustGateAlternative` entries. */
export interface InternedOrClause {
  readonly anyOf: readonly (CfcAtom | TrustGateAlternative)[];
}

/** Confidentiality clause accepted by `ConfClassInterner`. */
export type InternedConfClause =
  | CfcConfClause
  | TrustGateAlternative
  | InternedOrClause;

/** Cross-space persisted label representation mode (CFC §4.6.4.1). */
export type CrossSpaceRedactionMode = "public" | "commitment" | "reference";

/** Configuration options for {@link ConfClassInterner}. */
export interface ConfClassInternerOptions {
  /**
   * Coarse bucket width in seconds used to quantize `coarseExpiryBucketSec`
   * downward (fail-closed). Must be `>= 1`; defaults to `1`.
   */
  readonly coarseExpiryBucketSizeSec?: number;
}

/** Slot target scheduled in {@link ExpiryTimerWheel}. */
export interface ExpirySlotTarget {
  /** Owning relation or statement identifier. */
  readonly relationId: RelationId;

  /** Canonical primary-key string of the row. */
  readonly primaryKey: string;

  /** Zero-based slot index within the row descriptor. */
  readonly slotId: SlotId;
}

/** Configuration options for {@link ExpiryTimerWheel}. */
export interface ExpiryTimerWheelOptions {
  /** Coarse tick granularity in seconds (`>= 1`, CFC §8.12.6). Defaults to `1`. */
  readonly tickWidthSec?: number;
}

const PAIR_PACK_BASE = 0x1000000;

/**
 * Returns `true` when `value` is a `TrustGateAlternative` emitted by Stage 1.
 */
export function isTrustGateAlternative(
  value: unknown,
): value is TrustGateAlternative {
  return (
    isObjectNotArray(value) &&
    value.kind === "TrustGate" &&
    typeof value.concept === "string" &&
    value.concept.length > 0 &&
    typeof value.homePolicyId === "string" &&
    value.homePolicyId.length > 0 &&
    Object.hasOwn(value, "atom")
  );
}

/**
 * Extracts the finite `Expires` timestamp if `atom` is the canonical two-field
 * `{ type: Expires, timestamp }` shape, or `undefined` otherwise.
 */
function canonicalExpiresTimestamp(atom: unknown): number | undefined {
  if (!isObjectNotArray(atom)) return undefined;
  if (
    Object.keys(atom).length === 2 &&
    atom.type === CFC_ATOM_TYPE.Expires &&
    typeof atom.timestamp === "number" &&
    Number.isFinite(atom.timestamp)
  ) {
    return atom.timestamp;
  }
  return undefined;
}

/**
 * Computes the latest epoch second at which `clause` still has at least one
 * active alternative (`Infinity` if any non-`Expires` alternative exists, `-1`
 * if empty or malformed).
 */
function clauseMaxExpirySec(clause: InternedConfClause): number {
  const alts = clauseAlternatives(clause as CfcConfClause);
  if (alts.length === 0) return -1;
  let maxSec = -1;
  for (const alt of alts) {
    const ts = canonicalExpiresTimestamp(alt);
    if (ts === undefined) {
      return Infinity;
    }
    if (ts > maxSec) {
      maxSec = ts;
    }
  }
  return maxSec;
}

/**
 * Computes the earliest finite `Expires` timestamp anywhere in `clauses`, or
 * `Infinity` if no canonical `Expires` atom is present.
 */
function earliestFiniteExpirySec(
  clauses: readonly InternedConfClause[],
): number {
  let minSec = Infinity;
  for (const clause of clauses) {
    for (const alt of clauseAlternatives(clause as CfcConfClause)) {
      const ts = canonicalExpiresTimestamp(alt);
      if (ts !== undefined && ts < minSec) {
        minSec = ts;
      }
    }
  }
  return minSec;
}

/** Deeply freezes a plain JSON-like clause value so interned clauses stay immutable. */
function freezeClauseTree<T>(value: T): T {
  if (Array.isArray(value)) {
    for (const item of value) {
      freezeClauseTree(item);
    }
    return Object.freeze(value);
  }
  if (isObjectNotArray(value)) {
    for (const field of Object.values(value)) {
      freezeClauseTree(field);
    }
    return Object.freeze(value);
  }
  return value;
}

/**
 * Canonicalizes a single clause's interior via `@commonfabric/runner/cfc`
 * without collapsing distinct clauses or absorbing `Expires` bounds.
 */
function canonicalizeSingleClause(
  clause: InternedConfClause,
): InternedConfClause {
  const normalized = normalizeClause(clause as CfcConfClause);
  return freezeClauseTree(structuredClone(normalized)) as InternedConfClause;
}

/**
 * Low-cardinality syntactic CNF interner assigning compact integer
 * `ConfClassId`s (`0` = public) with `O(1)` memoized `joinConf` and
 * `canFlowStructural`.
 */
export class ConfClassInterner {
  readonly #bucketSizeSec: number;
  readonly #clausesById: (readonly InternedConfClause[])[] = [
    Object.freeze([]),
  ];
  readonly #coarseExpiryById: number[] = [Infinity];
  readonly #hasExpiryById: boolean[] = [false];
  readonly #hasTrustGateById: boolean[] = [false];
  readonly #hasReadFailedById: boolean[] = [false];
  readonly #isDataClassById: boolean[] = [true];
  readonly #dataClassIds: ConfClassId[] = [PUBLIC_CONF_ID];
  readonly #idByDigestKey = new Map<string, ConfClassId[]>([["", [0]]]);
  readonly #joinCache = new Map<number, ConfClassId>();
  readonly #joinOverflowCache = new Map<string, ConfClassId>();
  readonly #flowValidUntilCache = new Map<number, number>();
  readonly #flowValidUntilOverflowCache = new Map<string, number>();
  readonly #redactionCache = new Map<string, ConfClassId>();

  /** Constructs an instance with optional coarse expiry bucketing settings. */
  constructor(options: ConfClassInternerOptions = {}) {
    const bucketSize = options.coarseExpiryBucketSizeSec ?? 1;
    if (!Number.isFinite(bucketSize) || bucketSize < 1) {
      throw new RangeError(
        `coarseExpiryBucketSizeSec must be a finite number >= 1, got ${bucketSize}`,
      );
    }
    this.#bucketSizeSec = Math.floor(bucketSize);
  }

  //
  // Instance members
  //

  /** Number of distinct interned confidentiality classes, including `0`. */
  get size(): number {
    return this.#clausesById.length;
  }

  /** Interned data confidentiality classes (excluding viewer display ceilings). */
  get dataClassIds(): readonly ConfClassId[] {
    return this.#dataClassIds;
  }

  /** Returns `true` when `confId` is used as a data label rather than solely a sink ceiling. */
  isDataClass(confId: ConfClassId): boolean {
    this.#assertKnownId(confId);
    return this.#isDataClassById[confId];
  }

  /**
   * Interns a CNF clause list into a compact `ConfClassId`.
   *
   * Deduplicates only syntactically identical canonical clauses (CFC §4.4.5
   * non-absorption) and orders the clause set canonically so `joinConf` is
   * commutative, associative, and idempotent.
   */
  intern(
    clauses: readonly InternedConfClause[],
    counters?: WorkCounters,
    options?: { readonly boundaryCeilingOnly?: boolean },
  ): ConfClassId {
    if (clauses.length === 0) {
      return PUBLIC_CONF_ID;
    }
    const labelNormalized = canonicalizeCfcLabel({
      confidentiality: clauses as CfcConfClause[],
    } as IFCLabel);
    const rawClauses = (labelNormalized.confidentiality ??
      []) as readonly InternedConfClause[];
    const deduped: { clause: InternedConfClause; digest: string }[] = [];
    const seenByDigest = new Map<string, InternedConfClause[]>();
    for (const rawClause of rawClauses) {
      const canonical = canonicalizeSingleClause(rawClause);
      const digest = cfcCanonicalClauseDigest(canonical as CfcConfClause);
      const bucket = seenByDigest.get(digest);
      if (bucket !== undefined) {
        if (
          bucket.some((existing) =>
            clausesEqual(existing as CfcConfClause, canonical as CfcConfClause)
          )
        ) {
          continue;
        }
        bucket.push(canonical);
      } else {
        seenByDigest.set(digest, [canonical]);
      }
      deduped.push({ clause: canonical, digest });
    }
    deduped.sort((left, right) => utf8Compare(left.digest, right.digest));
    const orderedClauses: InternedConfClause[] = [];
    const digestParts: string[] = [];
    for (const entry of deduped) {
      orderedClauses.push(entry.clause);
      digestParts.push(entry.digest);
    }
    const lookupKey = digestParts.join("|");
    const candidates = this.#idByDigestKey.get(lookupKey);
    if (candidates !== undefined) {
      for (const candidateId of candidates) {
        if (
          this.#clausesMatch(this.#clausesById[candidateId], orderedClauses)
        ) {
          if (
            options?.boundaryCeilingOnly !== true &&
            !this.#isDataClassById[candidateId]
          ) {
            this.#isDataClassById[candidateId] = true;
            this.#dataClassIds.push(candidateId);
            this.#joinCache.clear();
            this.#joinOverflowCache.clear();
          }
          return candidateId;
        }
      }
    }
    if (counters !== undefined) {
      counters.cfcChecks += 1;
    }
    const id = this.#clausesById.length;
    const minExpiry = earliestFiniteExpirySec(orderedClauses);
    const hasExpiry = Number.isFinite(minExpiry);
    const coarseBucket = hasExpiry
      ? Math.floor(minExpiry / this.#bucketSizeSec) * this.#bucketSizeSec
      : Infinity;
    const hasTrustGate = orderedClauses.some((clause) =>
      clauseAlternatives(clause as CfcConfClause).some(isTrustGateAlternative)
    );
    const hasReadFailed = orderedClauses.some((clause) =>
      clauseBearsReadFailedMarker(clause)
    );
    this.#clausesById.push(Object.freeze(orderedClauses));
    this.#coarseExpiryById.push(coarseBucket);
    this.#hasExpiryById.push(hasExpiry);
    this.#hasTrustGateById.push(hasTrustGate);
    this.#hasReadFailedById.push(hasReadFailed);
    const isData = options?.boundaryCeilingOnly !== true;
    this.#isDataClassById.push(isData);
    if (isData) {
      this.#dataClassIds.push(id);
    }
    if (candidates !== undefined) {
      candidates.push(id);
    } else {
      this.#idByDigestKey.set(lookupKey, [id]);
    }
    return id;
  }

  /** Returns the immutable canonical clause list for `confId`. */
  clausesOf(confId: ConfClassId): readonly InternedConfClause[] {
    this.#assertKnownId(confId);
    return this.#clausesById[confId];
  }

  /**
   * Returns the fail-closed coarse expiry bucket (`epochSec`) for `confId`, or
   * `Infinity` when no `Expires` atom is present.
   */
  coarseExpiryBucketSec(confId: ConfClassId): number {
    this.#assertKnownId(confId);
    return this.#coarseExpiryById[confId];
  }

  /** Returns `true` when `confId` carries at least one `TrustGate` alternative. */
  hasTrustGate(confId: ConfClassId): boolean {
    this.#assertKnownId(confId);
    return this.#hasTrustGateById[confId];
  }

  /** Returns `true` when `confId` carries the ungrantable read-failed marker. */
  hasReadFailedMarker(confId: ConfClassId): boolean {
    this.#assertKnownId(confId);
    return this.#hasReadFailedById[confId];
  }

  /**
   * Returns the CNF conjunction `a ⊔ b` with `O(1)` memoization on cache hit
   * and zero cross-clause `Expires` absorption.
   */
  joinConf(
    a: ConfClassId,
    b: ConfClassId,
    counters?: WorkCounters,
  ): ConfClassId {
    this.#assertKnownId(a);
    this.#assertKnownId(b);
    if (a === PUBLIC_CONF_ID) return b;
    if (b === PUBLIC_CONF_ID) return a;
    if (a === b) return a;
    const minId = a < b ? a : b;
    const maxId = a < b ? b : a;
    if (maxId < PAIR_PACK_BASE) {
      const packed = minId * PAIR_PACK_BASE + maxId;
      const cached = this.#joinCache.get(packed);
      if (cached !== undefined) {
        return cached;
      }
      const joined = this.#computeJoin(minId, maxId, counters);
      this.#joinCache.set(packed, joined);
      return joined;
    }
    const overflowKey = `${minId}:${maxId}`;
    const cached = this.#joinOverflowCache.get(overflowKey);
    if (cached !== undefined) {
      return cached;
    }
    const joined = this.#computeJoin(minId, maxId, counters);
    this.#joinOverflowCache.set(overflowKey, joined);
    return joined;
  }

  /**
   * Evaluates structural CNF flow `src -> dst` (at optional `nowSec`) using
   * `O(1)` memoized lookup tables, delegating misses to `clauseSubsumes`.
   */
  canFlowStructural(
    src: ConfClassId,
    dst: ConfClassId,
    nowSec?: number,
    counters?: WorkCounters,
  ): boolean {
    this.#assertKnownId(src);
    this.#assertKnownId(dst);
    if (src === PUBLIC_CONF_ID) {
      return true;
    }
    if (this.#hasReadFailedById[src]) {
      return false;
    }
    let maxValidSec: number | undefined;
    if (src < PAIR_PACK_BASE && dst < PAIR_PACK_BASE) {
      const packed = src * PAIR_PACK_BASE + dst;
      maxValidSec = this.#flowValidUntilCache.get(packed);
      if (maxValidSec === undefined) {
        if (counters !== undefined) {
          counters.cfcChecks += 1;
        }
        maxValidSec = this.#computeFlowValidUntilSec(src, dst);
        this.#flowValidUntilCache.set(packed, maxValidSec);
      }
    } else {
      const overflowKey = `${src}:${dst}`;
      maxValidSec = this.#flowValidUntilOverflowCache.get(overflowKey);
      if (maxValidSec === undefined) {
        if (counters !== undefined) {
          counters.cfcChecks += 1;
        }
        maxValidSec = this.#computeFlowValidUntilSec(src, dst);
        this.#flowValidUntilOverflowCache.set(overflowKey, maxValidSec);
      }
    }
    if (maxValidSec < 0) {
      return false;
    }
    if (nowSec === undefined) {
      return true;
    }
    return nowSec <= maxValidSec;
  }

  /**
   * Applies CFC §4.6.4.1 cross-space label redaction to `confId`, delegating to
   * `transformCfcLabelForCrossSpacePersist` / `commitCfcFieldValue`.
   */
  redactForCrossSpace(
    confId: ConfClassId,
    mode: CrossSpaceRedactionMode,
    counters?: WorkCounters,
  ): ConfClassId {
    this.#assertKnownId(confId);
    if (confId === PUBLIC_CONF_ID || mode === "public") {
      return confId;
    }
    const cacheKey = `${confId}:${mode}`;
    const cached = this.#redactionCache.get(cacheKey);
    if (cached !== undefined) {
      return cached;
    }
    const clauses = this.#clausesById[confId];
    let redactedId: ConfClassId;
    if (mode === "commitment") {
      const transformed = transformCfcLabelForCrossSpacePersist({
        confidentiality: clauses as CfcConfClause[],
      });
      redactedId = this.intern(
        (transformed.confidentiality ?? []) as readonly InternedConfClause[],
        counters,
      );
    } else {
      const refClauses: CfcConfClause[] = [];
      for (const clause of clauses) {
        const commitment: CfcFieldCommitment = commitCfcFieldValue(
          clause as CfcJsonValue,
        );
        refClauses.push({
          type: CROSS_SPACE_REFERENCE_ATOM_TYPE,
          commitment,
        });
      }
      redactedId = this.intern(refClauses, counters);
    }
    this.#redactionCache.set(cacheKey, redactedId);
    return redactedId;
  }

  /** Helper for `joinConf()`, which interns the combined clause lists. */
  #computeJoin(
    a: ConfClassId,
    b: ConfClassId,
    counters?: WorkCounters,
  ): ConfClassId {
    const clausesA = this.#clausesById[a];
    const clausesB = this.#clausesById[b];
    const combined: InternedConfClause[] = [];
    for (const clause of clausesA) combined.push(clause);
    for (const clause of clausesB) combined.push(clause);
    const ceilingOnly = !this.#isDataClassById[a] || !this.#isDataClassById[b];
    return this.intern(
      combined,
      counters,
      ceilingOnly ? { boundaryCeilingOnly: true } : undefined,
    );
  }

  /**
   * Helper for `canFlowStructural()`, which computes the upper time bound
   * (`Infinity` for unconditional flow, `-1` for refusal) over `clauseSubsumes`.
   */
  #computeFlowValidUntilSec(src: ConfClassId, dst: ConfClassId): number {
    const srcClauses = this.#clausesById[src];
    const dstClauses = this.#clausesById[dst];
    if (dstClauses.length === 0) {
      return -1;
    }
    let overallMaxValid = Infinity;
    for (const srcClause of srcClauses) {
      if (clauseBearsReadFailedMarker(srcClause)) {
        return -1;
      }
      const srcClauseMax = clauseMaxExpirySec(srcClause);
      if (srcClauseMax < 0) {
        return -1;
      }
      let bestWitnessMax = -1;
      for (const dstClause of dstClauses) {
        if (
          !clauseSubsumes(
            dstClause as CfcConfClause,
            srcClause as CfcConfClause,
          )
        ) {
          continue;
        }
        const dstClauseMax = clauseMaxExpirySec(dstClause);
        if (dstClauseMax < 0) continue;
        const pairMax = dstClauseMax < srcClauseMax
          ? dstClauseMax
          : srcClauseMax;
        if (pairMax > bestWitnessMax) {
          bestWitnessMax = pairMax;
        }
      }
      if (bestWitnessMax < 0) {
        return -1;
      }
      if (bestWitnessMax < overallMaxValid) {
        overallMaxValid = bestWitnessMax;
      }
    }
    return overallMaxValid;
  }

  /** Helper for `intern()`, which resolves digest collisions structurally. */
  #clausesMatch(
    left: readonly InternedConfClause[],
    right: readonly InternedConfClause[],
  ): boolean {
    if (left.length !== right.length) return false;
    for (let i = 0; i < left.length; i++) {
      if (
        !clausesEqual(left[i] as CfcConfClause, right[i] as CfcConfClause)
      ) {
        return false;
      }
    }
    return true;
  }

  /** Validates that `confId` has been interned in this instance. */
  #assertKnownId(confId: ConfClassId): void {
    if (
      !Number.isInteger(confId) || confId < 0 ||
      confId >= this.#clausesById.length
    ) {
      throw new RangeError(`Unknown ConfClassId: ${confId}`);
    }
  }

  /**
   * Exports all interned `ConfClassId` definitions (`1 .. size - 1`) so durable
   * stores can persist and reload dynamically joined classes across restarts.
   */
  exportCatalog(): readonly {
    readonly id: ConfClassId;
    readonly clauses: readonly InternedConfClause[];
    readonly isDataClass: boolean;
  }[] {
    const entries: {
      readonly id: ConfClassId;
      readonly clauses: readonly InternedConfClause[];
      readonly isDataClass: boolean;
    }[] = [];
    for (let id = 1; id < this.#clausesById.length; id++) {
      entries.push({
        id,
        clauses: this.#clausesById[id],
        isDataClass: this.#isDataClassById[id],
      });
    }
    return entries;
  }

  /**
   * Restores interned `ConfClassId` definitions exported by `exportCatalog()`
   * at their original numeric slot IDs.
   */
  importCatalog(
    entries: readonly {
      readonly id: ConfClassId;
      readonly clauses: readonly InternedConfClause[];
      readonly isDataClass?: boolean;
    }[],
  ): void {
    const sorted = [...entries].sort((a, b) => a.id - b.id);
    for (const entry of sorted) {
      if (entry.id <= PUBLIC_CONF_ID) continue;
      while (this.#clausesById.length < entry.id) {
        const padSlot = this.#clausesById.length;
        this.intern([`cfc-catalog-pad:${padSlot}`], undefined, {
          boundaryCeilingOnly: true,
        });
      }
      const isData = entry.isDataClass !== false;
      if (entry.id < this.#clausesById.length) {
        if (isData && !this.#isDataClassById[entry.id]) {
          this.#isDataClassById[entry.id] = true;
          this.#dataClassIds.push(entry.id);
          this.#joinCache.clear();
          this.#joinOverflowCache.clear();
        }
        continue;
      }
      const interned = this.intern(
        entry.clauses,
        undefined,
        isData ? undefined : { boundaryCeilingOnly: true },
      );
      if (interned !== entry.id) {
        const cloneClauses = Object.freeze([...this.#clausesById[interned]]);
        this.#clausesById.push(cloneClauses);
        this.#coarseExpiryById.push(this.#coarseExpiryById[interned]);
        this.#hasExpiryById.push(this.#hasExpiryById[interned]);
        this.#hasTrustGateById.push(this.#hasTrustGateById[interned]);
        this.#hasReadFailedById.push(this.#hasReadFailedById[interned]);
        this.#isDataClassById.push(isData);
        if (isData) {
          this.#dataClassIds.push(entry.id);
        }
      }
    }
  }
}

interface WheelHeapEntry {
  readonly key: string;
  readonly target: ExpirySlotTarget;
  expiryEpochSec: number;
}

/** Builds a collision-free key for `(relationId, slotId, primaryKey)`. */
function wheelTargetKey(target: ExpirySlotTarget): string {
  return `${target.relationId}\0${target.slotId}\0${target.primaryKey}`;
}

/**
 * Per-space min-heap over `(relationId, primaryKey, slotId) -> expiryEpochSec`
 * operating on `>= 1 s` coarse ticks (CFC §8.12.6) so expired slots retract in
 * `O(K log N)` without scanning unexpired rows.
 */
export class ExpiryTimerWheel {
  readonly #tickWidthSec: number;
  readonly #heap: WheelHeapEntry[] = [];
  readonly #indexByKey = new Map<string, number>();
  #lastTickSec: number | undefined;

  /** Constructs an instance with a coarse tick width of at least `1` second. */
  constructor(options: ExpiryTimerWheelOptions = {}) {
    const tickWidth = options.tickWidthSec ?? 1;
    if (!Number.isFinite(tickWidth) || tickWidth < 1) {
      throw new RangeError(
        `tickWidthSec must be a finite number >= 1, got ${tickWidth}`,
      );
    }
    this.#tickWidthSec = Math.floor(tickWidth);
  }

  //
  // Instance members
  //

  /** Number of currently scheduled slot deadlines. */
  get size(): number {
    return this.#heap.length;
  }

  /** Most recent coarse tick processed by `advanceTo()`, or `undefined`. */
  get lastTickSec(): number | undefined {
    return this.#lastTickSec;
  }

  /**
   * Schedules or updates `target` to expire at `expiryEpochSec`. Passing
   * `Infinity` cancels any existing deadline for `target`.
   */
  schedule(target: ExpirySlotTarget, expiryEpochSec: number): void {
    if (expiryEpochSec === Infinity) {
      this.cancel(target);
      return;
    }
    if (!Number.isFinite(expiryEpochSec)) {
      throw new RangeError(
        `expiryEpochSec must be finite or Infinity, got ${expiryEpochSec}`,
      );
    }
    const key = wheelTargetKey(target);
    const existingIdx = this.#indexByKey.get(key);
    if (existingIdx !== undefined) {
      const prev = this.#heap[existingIdx].expiryEpochSec;
      this.#heap[existingIdx].expiryEpochSec = expiryEpochSec;
      if (expiryEpochSec < prev) {
        this.#siftUp(existingIdx);
      } else if (expiryEpochSec > prev) {
        this.#siftDown(existingIdx);
      }
      return;
    }
    const idx = this.#heap.length;
    this.#heap.push({
      key,
      target: {
        relationId: target.relationId,
        primaryKey: target.primaryKey,
        slotId: target.slotId,
      },
      expiryEpochSec,
    });
    this.#indexByKey.set(key, idx);
    this.#siftUp(idx);
  }

  /** Cancels any scheduled deadline for `target` and returns whether it existed. */
  cancel(target: ExpirySlotTarget): boolean {
    const key = wheelTargetKey(target);
    const idx = this.#indexByKey.get(key);
    if (idx === undefined) {
      return false;
    }
    this.#removeAt(idx);
    return true;
  }

  /** Returns the earliest scheduled `expiryEpochSec`, or `undefined` if empty. */
  peekNextExpirySec(): number | undefined {
    return this.#heap.length > 0 ? this.#heap[0].expiryEpochSec : undefined;
  }

  /**
   * Advances the coarse clock to `nowEpochSec` (`>= tickWidthSec` grid,
   * CFC §8.12.6) and pops all targets with `expiryEpochSec <= lastTickSec`,
   * including entries scheduled at or below the current tick after an earlier
   * `advanceTo()` call.
   */
  advanceTo(nowEpochSec: number): readonly ExpirySlotTarget[] {
    if (!Number.isFinite(nowEpochSec)) {
      throw new RangeError(
        `nowEpochSec must be a finite number, got ${nowEpochSec}`,
      );
    }
    const tickSec = Math.floor(nowEpochSec / this.#tickWidthSec) *
      this.#tickWidthSec;
    if (this.#lastTickSec !== undefined && tickSec < this.#lastTickSec) {
      return [];
    }
    if (this.#lastTickSec === undefined || tickSec > this.#lastTickSec) {
      this.#lastTickSec = tickSec;
    }
    const cutoffSec = this.#lastTickSec;
    const expired: ExpirySlotTarget[] = [];
    while (
      this.#heap.length > 0 &&
      this.#heap[0].expiryEpochSec <= cutoffSec
    ) {
      const root = this.#removeAt(0);
      expired.push(root.target);
    }
    return expired;
  }

  /** Helper for heap removal at `idx`, keeping `#indexByKey` consistent. */
  #removeAt(idx: number): WheelHeapEntry {
    const removed = this.#heap[idx];
    this.#indexByKey.delete(removed.key);
    const last = this.#heap.pop()!;
    if (idx < this.#heap.length) {
      this.#heap[idx] = last;
      this.#indexByKey.set(last.key, idx);
      if (last.expiryEpochSec < removed.expiryEpochSec) {
        this.#siftUp(idx);
      } else {
        this.#siftDown(idx);
      }
    }
    return removed;
  }

  /** Helper restoring min-heap invariant upward from `idx`. */
  #siftUp(idx: number): void {
    let current = idx;
    while (current > 0) {
      const parent = (current - 1) >> 1;
      if (
        this.#heap[current].expiryEpochSec >= this.#heap[parent].expiryEpochSec
      ) {
        break;
      }
      this.#swap(current, parent);
      current = parent;
    }
  }

  /** Helper restoring min-heap invariant downward from `idx`. */
  #siftDown(idx: number): void {
    let current = idx;
    const length = this.#heap.length;
    while (true) {
      const left = current * 2 + 1;
      if (left >= length) break;
      const right = left + 1;
      let smallest = left;
      if (
        right < length &&
        this.#heap[right].expiryEpochSec < this.#heap[left].expiryEpochSec
      ) {
        smallest = right;
      }
      if (
        this.#heap[current].expiryEpochSec <=
          this.#heap[smallest].expiryEpochSec
      ) {
        break;
      }
      this.#swap(current, smallest);
      current = smallest;
    }
  }

  /** Swaps two heap nodes and updates `#indexByKey`. */
  #swap(i: number, j: number): void {
    const a = this.#heap[i];
    const b = this.#heap[j];
    this.#heap[i] = b;
    this.#heap[j] = a;
    this.#indexByKey.set(b.key, i);
    this.#indexByKey.set(a.key, j);
  }
}
