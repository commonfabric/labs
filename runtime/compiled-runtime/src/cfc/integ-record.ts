/**
 * Sorted-slice integrity record table (`IntegRecordTable`) and `O(1)`
 * sequence-bound value-witness registry (`ValueWitnessRegistry`).
 *
 * Atoms are interned into unbounded `u32` identifiers across three sorted
 * `Uint32Array` slices (`hereditary`, `valueBound`, `provenance`) so there is
 * no 64-bit bitmask width ceiling.
 */

import { CFC_ATOM_TYPE, type CfcAtom } from "@commonfabric/api/cfc";
import { hashStringOf } from "@commonfabric/data-model";
import { deepEqual } from "@commonfabric/js-values/deep-equal";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";
import {
  atomEntails,
  type AtomPattern,
  matchAtomPattern,
  type TrustResolver,
} from "@commonfabric/runner/cfc";

import type { IntegRecordId, SeqNo, SlotId } from "../types.ts";

/** Empty integrity record identifier (`hereditary`, `valueBound`, `provenance` all empty). */
export const EMPTY_INTEG_ID: IntegRecordId = 0;

/** CFC §15.1 / §3.1.6.1 integrity propagation class. */
export type IntegrityPropagationClass =
  | "hereditary"
  | "value-bound"
  | "provenance";

/** Immutable sorted-slice integrity record stored in {@link IntegRecordTable}. */
export interface IntegRecord {
  /** Compact interned identifier (`0` for the empty record). */
  readonly id: IntegRecordId;

  /** Sorted `u32` IDs of `hereditary` integrity atoms. */
  readonly hereditary: Uint32Array;

  /** Sorted `u32` IDs of `value-bound` integrity atoms. */
  readonly valueBound: Uint32Array;

  /** Sorted `u32` IDs of `provenance` integrity atoms. */
  readonly provenance: Uint32Array;
}

/** Input slices for `IntegRecordTable.internRecord()`. */
export interface IntegRecordSlicesInput {
  readonly hereditary?: readonly CfcAtom[];
  readonly valueBound?: readonly CfcAtom[];
  readonly provenance?: readonly CfcAtom[];
}

/** Optional live slot context for verifying value-bound witnesses at read time. */
export interface LiveWitnessContext {
  /** Canonical entity key owning the slot. */
  readonly entityKey: string;

  /** Zero-based slot index within the row descriptor. */
  readonly slotId: SlotId;

  /** Sequence number of the latest write to this specific slot. */
  readonly currentSlotWriteSeq: SeqNo;

  /** Optional per-call registry override; defaults to table's registry. */
  readonly witnessRegistry?: ValueWitnessRegistry;

  /** Optional trust closure for `Concept`-valued floor requirements. */
  readonly trustResolver?: TrustResolver;

  /** Acting principal DID for `Concept`-valued floor evaluation. */
  readonly actingPrincipal?: string;
}

const EMPTY_U32 = new Uint32Array(0);
const PAIR_PACK_BASE = 0x1000000;
const ATOM_URI = "https://commonfabric.org/cfc/atom/";

const CLASS_BY_TYPE: ReadonlyMap<string, IntegrityPropagationClass> = new Map([
  [CFC_ATOM_TYPE.PolicyCertified, "hereditary"],
  [CFC_ATOM_TYPE.InjectionSafe, "value-bound"],
  [CFC_ATOM_TYPE.LinkReference, "value-bound"],
  [CFC_ATOM_TYPE.Caveat, "value-bound"],
  [CFC_ATOM_TYPE.CaveatScreened, "value-bound"],
  [CFC_ATOM_TYPE.Resource, "value-bound"],
  [CFC_ATOM_TYPE.Builtin, "value-bound"],
  [CFC_ATOM_TYPE.TransformedBy, "value-bound"],
  [CFC_ATOM_TYPE.UserSurfaceInput, "value-bound"],
  [CFC_ATOM_TYPE.ExternalIngest, "provenance"],
  [CFC_ATOM_TYPE.LlmDerived, "provenance"],
  [CFC_ATOM_TYPE.Origin, "provenance"],
  [CFC_ATOM_TYPE.PromptSlotBound, "provenance"],
  [CFC_ATOM_TYPE.PromptSlotInfluence, "provenance"],
  [CFC_ATOM_TYPE.BoundaryContext, "provenance"],
  [CFC_ATOM_TYPE.CaveatAssessment, "provenance"],
  [CFC_ATOM_TYPE.DisclaimerAttached, "provenance"],
  [CFC_ATOM_TYPE.DisclosureAcknowledged, "provenance"],
  [CFC_ATOM_TYPE.DisclosureRendered, "provenance"],
  [CFC_ATOM_TYPE.HasRole, "provenance"],
]);

const UNLISTED_PROVENANCE_FAMILIES: ReadonlySet<string> = new Set(
  [
    "AddMemberIntent",
    "Attestation",
    "AudienceRepresents",
    "AudioTrigger",
    "CaveatWarningRendered",
    "ClientAppAttested",
    "DeviceTier",
    "GestureProvenance",
    "PromptInfluenceVerified",
    "RuntimeImage",
    "RuntimeObservationLimited",
    "RuntimeObservationProfile",
    "RuntimeProfile",
    "RuntimeProvider",
    "RuntimeTEE",
    "SinkContentDisclaimerAttached",
    "TrustedProvider",
    "UIIntent",
    "UIRuntime",
    "UserAcknowledgedCaveat",
  ].map((name) => `${ATOM_URI}${name}`),
);

/**
 * Recognizes the canonical `{ type: Concept, uri }` integrity guard (CFC
 * §4.4.5), returning `{ uri: undefined }` fail-closed for malformed Concept
 * patterns and `undefined` for non-Concept patterns.
 */
function parseConceptGuard(
  pattern: unknown,
): { readonly uri: string | undefined } | undefined {
  if (
    !isObjectNotArray(pattern) ||
    (pattern as { type?: unknown }).type !== CFC_ATOM_TYPE.Concept
  ) {
    return undefined;
  }
  const uri = (pattern as { uri?: unknown }).uri;
  if (
    Object.keys(pattern).length !== 2 ||
    typeof uri !== "string" ||
    uri.length === 0
  ) {
    return { uri: undefined };
  }
  return { uri };
}

/**
 * Classifies `atom` into `"hereditary"`, `"value-bound"`, or `"provenance"`
 * following the CFC §15 / §3.1.6.1 registry (unknown atoms fail safe to
 * `"value-bound"`).
 */
export function classifyIntegrityAtom(
  atom: CfcAtom,
): IntegrityPropagationClass {
  if (isObjectOrArray(atom) && typeof atom.type === "string") {
    const known = CLASS_BY_TYPE.get(atom.type);
    if (known !== undefined) return known;
    if (UNLISTED_PROVENANCE_FAMILIES.has(atom.type)) return "provenance";
  }
  return "value-bound";
}

/** Deeply freezes plain objects/arrays inside `atom`. */
function freezeAtom<T>(value: T): T {
  if (Array.isArray(value)) {
    for (const item of value) freezeAtom(item);
    return Object.freeze(value);
  }
  if (isObjectOrArray(value)) {
    for (const field of Object.values(value)) freezeAtom(field);
    return Object.freeze(value);
  }
  return value;
}

/** Canonical lookup key for `atom` (`"s:<str>"` for strings, `"j:<hash>"` for structured atoms). */
function canonicalAtomKey(atom: CfcAtom): string {
  if (typeof atom === "string") {
    return `s:${atom}`;
  }
  return `j:${hashStringOf(atom)}`;
}

/** Deduplicates and sorts `ids` ascending into a `Uint32Array`. */
function sortedUniqueU32(ids: readonly number[]): Uint32Array {
  if (ids.length === 0) return EMPTY_U32;
  const copy = [...ids].sort((a, b) => a - b);
  let uniqueCount = 1;
  for (let i = 1; i < copy.length; i++) {
    if (copy[i] !== copy[uniqueCount - 1]) {
      copy[uniqueCount] = copy[i];
      uniqueCount += 1;
    }
  }
  const out = new Uint32Array(uniqueCount);
  for (let i = 0; i < uniqueCount; i++) {
    out[i] = copy[i];
  }
  return out;
}

/** Two-pointer intersection of two ascending sorted `Uint32Array` slices. */
function intersectSortedU32(a: Uint32Array, b: Uint32Array): Uint32Array {
  if (a.length === 0 || b.length === 0) return EMPTY_U32;
  const minLen = a.length < b.length ? a.length : b.length;
  const scratch = new Uint32Array(minLen);
  let i = 0;
  let j = 0;
  let outLen = 0;
  while (i < a.length && j < b.length) {
    const va = a[i];
    const vb = b[j];
    if (va === vb) {
      scratch[outLen] = va;
      outLen += 1;
      i += 1;
      j += 1;
    } else if (va < vb) {
      i += 1;
    } else {
      j += 1;
    }
  }
  if (outLen === 0) return EMPTY_U32;
  return outLen === scratch.length ? scratch : scratch.subarray(0, outLen);
}

/** Binary search membership check on a sorted `Uint32Array`. */
function containsSortedU32(slice: Uint32Array, target: number): boolean {
  let lo = 0;
  let hi = slice.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    const value = slice[mid];
    if (value === target) return true;
    if (value < target) {
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return false;
}

/** Encodes a slice triple as a unique lookup key. */
function recordSliceKey(
  hereditary: Uint32Array,
  valueBound: Uint32Array,
  provenance: Uint32Array,
): string {
  if (
    hereditary.length === 0 && valueBound.length === 0 &&
    provenance.length === 0
  ) {
    return "||";
  }
  return `${hereditary.join(",")}|${valueBound.join(",")}|${
    provenance.join(",")
  }`;
}

/** Collision-free key for `(entityKey, slotId)`. */
function slotWitnessKey(entityKey: string, slotId: SlotId): string {
  return `${slotId}\0${entityKey}`;
}

/**
 * `O(1)` sequence-bound registry tracking value-specific integrity witnesses
 * (such as `GPSMeasurement(valueDigest)` or `CaveatScreened(valueRef)`) against
 * `(entityKey, slotId, boundSlotWriteSeq, atomId)`. Any subsequent slot write
 * advances `currentSlotWriteSeq`, invalidating stale witnesses automatically.
 */
export class ValueWitnessRegistry {
  readonly #bySlot = new Map<string, Map<number, SeqNo>>();
  #entryCount = 0;

  //
  // Instance members
  //

  /** Total number of registered `(entityKey, slotId, atomId)` witness bindings. */
  get size(): number {
    return this.#entryCount;
  }

  /**
   * Binds `atomId` as a valid value-specific witness for `(entityKey, slotId)`
   * at `boundSlotWriteSeq`.
   */
  bind(
    entityKey: string,
    slotId: SlotId,
    boundSlotWriteSeq: SeqNo,
    atomId: number,
  ): void {
    const key = slotWitnessKey(entityKey, slotId);
    let slotMap = this.#bySlot.get(key);
    if (slotMap === undefined) {
      slotMap = new Map();
      this.#bySlot.set(key, slotMap);
    }
    if (!slotMap.has(atomId)) {
      this.#entryCount += 1;
    }
    slotMap.set(atomId, boundSlotWriteSeq);
  }

  /**
   * Returns `true` in `O(1)` iff `atomId` was bound to `(entityKey, slotId)`
   * at the exact `currentSlotWriteSeq`.
   */
  isValid(
    entityKey: string,
    slotId: SlotId,
    atomId: number,
    currentSlotWriteSeq: SeqNo,
  ): boolean {
    const slotMap = this.#bySlot.get(slotWitnessKey(entityKey, slotId));
    if (slotMap === undefined) return false;
    return slotMap.get(atomId) === currentSlotWriteSeq;
  }

  /** Returns `true` when any write sequence is recorded for `(entityKey, slotId, atomId)`. */
  hasBinding(entityKey: string, slotId: SlotId, atomId: number): boolean {
    const slotMap = this.#bySlot.get(slotWitnessKey(entityKey, slotId));
    return slotMap !== undefined && slotMap.has(atomId);
  }

  /** Removes all witness bindings associated with `(entityKey, slotId)`. */
  invalidateSlot(entityKey: string, slotId: SlotId): boolean {
    const key = slotWitnessKey(entityKey, slotId);
    const slotMap = this.#bySlot.get(key);
    if (slotMap === undefined) return false;
    this.#entryCount -= slotMap.size;
    this.#bySlot.delete(key);
    return true;
  }

  /** Removes all registered witness bindings. */
  clear(): void {
    this.#bySlot.clear();
    this.#entryCount = 0;
  }
}

/**
 * Sorted-slice integrity interner supporting unbounded `u32` atom IDs, all four
 * CFC integrity transitions, and live `ValueWitnessRegistry` floor checks.
 */
export class IntegRecordTable {
  readonly #witnessRegistry?: ValueWitnessRegistry;
  readonly #atomsById: (CfcAtom | undefined)[] = [undefined];
  readonly #atomKeysById: string[] = [""];
  readonly #atomClassesById: IntegrityPropagationClass[] = ["value-bound"];
  readonly #atomIdsByKey = new Map<string, number[]>();
  readonly #recordsById: IntegRecord[] = [
    Object.freeze({
      id: EMPTY_INTEG_ID,
      hereditary: EMPTY_U32,
      valueBound: EMPTY_U32,
      provenance: EMPTY_U32,
    }),
  ];
  readonly #idBySliceKey = new Map<string, IntegRecordId>([
    ["||", EMPTY_INTEG_ID],
  ]);
  readonly #projectCache = new Map<IntegRecordId, IntegRecordId>();
  readonly #transformCache = new Map<string, IntegRecordId>();
  readonly #meetCache = new Map<number, IntegRecordId>();
  readonly #meetOverflowCache = new Map<string, IntegRecordId>();

  /** Constructs an instance optionally backed by `witnessRegistry`. */
  constructor(witnessRegistry?: ValueWitnessRegistry) {
    this.#witnessRegistry = witnessRegistry;
  }

  //
  // Instance members
  //

  /** Number of distinct interned integrity atoms. */
  get atomCount(): number {
    return this.#atomsById.length - 1;
  }

  /** Number of distinct interned `IntegRecord`s, including `0`. */
  get recordCount(): number {
    return this.#recordsById.length;
  }

  /**
   * Interns `atom` into an unbounded `u32` atom ID (`>= 1`). Throws if `atom`
   * was already interned under a conflicting `propagationClass`.
   */
  internAtom(
    atom: CfcAtom,
    propagationClass?: IntegrityPropagationClass,
  ): number {
    const key = canonicalAtomKey(atom);
    const existingId = this.#lookupAtomId(key, atom);
    if (existingId !== undefined) {
      if (
        propagationClass !== undefined &&
        this.#atomClassesById[existingId] !== propagationClass
      ) {
        throw new Error(
          `Integrity atom ${key} already interned with propagationClass "${
            this.#atomClassesById[existingId]
          }", cannot re-intern as "${propagationClass}"`,
        );
      }
      return existingId;
    }
    const id = this.#atomsById.length;
    const frozen = freezeAtom(
      typeof atom === "string" ? atom : structuredClone(atom),
    );
    const cls = propagationClass ?? classifyIntegrityAtom(frozen);
    this.#atomsById.push(frozen);
    this.#atomKeysById.push(key);
    this.#atomClassesById.push(cls);
    const bucket = this.#atomIdsByKey.get(key);
    if (bucket !== undefined) {
      bucket.push(id);
    } else {
      this.#atomIdsByKey.set(key, [id]);
    }
    return id;
  }

  /** Returns the canonical `CfcAtom` for `atomId`. */
  atomOf(atomId: number): CfcAtom {
    this.#assertKnownAtomId(atomId);
    return this.#atomsById[atomId]!;
  }

  /** Returns the canonical lookup key string for `atomId`. */
  atomKeyOf(atomId: number): string {
    this.#assertKnownAtomId(atomId);
    return this.#atomKeysById[atomId];
  }

  /** Returns the propagation class registered for `atomId`. */
  atomClassOf(atomId: number): IntegrityPropagationClass {
    this.#assertKnownAtomId(atomId);
    return this.#atomClassesById[atomId];
  }

  /**
   * Interns explicit `hereditary`, `valueBound`, and `provenance` atom arrays
   * into a canonical sorted-slice `IntegRecordId`.
   */
  internRecord(slices: IntegRecordSlicesInput): IntegRecordId {
    const hIds: number[] = [];
    const vIds: number[] = [];
    const pIds: number[] = [];
    for (const atom of slices.hereditary ?? []) {
      hIds.push(this.internAtom(atom, "hereditary"));
    }
    for (const atom of slices.valueBound ?? []) {
      vIds.push(this.internAtom(atom, "value-bound"));
    }
    for (const atom of slices.provenance ?? []) {
      pIds.push(this.internAtom(atom, "provenance"));
    }
    return this.#internSortedSlices(
      sortedUniqueU32(hIds),
      sortedUniqueU32(vIds),
      sortedUniqueU32(pIds),
    );
  }

  /**
   * Interns a flat list of `CfcAtom`s, routing each atom into `hereditary`,
   * `valueBound`, or `provenance` according to its CFC §15 class.
   */
  internAtoms(atoms: readonly CfcAtom[]): IntegRecordId {
    if (atoms.length === 0) {
      return EMPTY_INTEG_ID;
    }
    const hIds: number[] = [];
    const vIds: number[] = [];
    const pIds: number[] = [];
    for (const atom of atoms) {
      const atomId = this.internAtom(atom);
      const cls = this.#atomClassesById[atomId];
      if (cls === "hereditary") {
        hIds.push(atomId);
      } else if (cls === "provenance") {
        pIds.push(atomId);
      } else {
        vIds.push(atomId);
      }
    }
    return this.#internSortedSlices(
      sortedUniqueU32(hIds),
      sortedUniqueU32(vIds),
      sortedUniqueU32(pIds),
    );
  }

  /**
   * Returns a defensive copy of the sorted-slice `IntegRecord` for `id` so
   * callers cannot mutate the interned backing `Uint32Array`s.
   */
  recordOf(id: IntegRecordId): IntegRecord {
    const rec = this.#internalRecordOf(id);
    return Object.freeze({
      id: rec.id,
      hereditary: rec.hereditary.slice(),
      valueBound: rec.valueBound.slice(),
      provenance: rec.provenance.slice(),
    });
  }

  /** Returns all `hereditary` atoms carried by `id`. */
  hereditaryAtomsOf(id: IntegRecordId): readonly CfcAtom[] {
    const rec = this.#internalRecordOf(id);
    return this.#decodeSlice(rec.hereditary);
  }

  /** Returns all live `valueBound` atoms carried by `id`. */
  valueBoundAtomsOf(
    id: IntegRecordId,
    liveContext?: LiveWitnessContext,
  ): readonly CfcAtom[] {
    const rec = this.#internalRecordOf(id);
    if (rec.valueBound.length === 0) return [];
    const registry = liveContext?.witnessRegistry ?? this.#witnessRegistry;
    if (liveContext === undefined || registry === undefined) {
      return this.#decodeSlice(rec.valueBound);
    }
    const out: CfcAtom[] = [];
    for (let i = 0; i < rec.valueBound.length; i++) {
      const atomId = rec.valueBound[i];
      if (
        registry.isValid(
          liveContext.entityKey,
          liveContext.slotId,
          atomId,
          liveContext.currentSlotWriteSeq,
        )
      ) {
        out.push(this.#atomsById[atomId]!);
      }
    }
    return out;
  }

  /** Returns all `provenance` atoms carried by `id`. */
  provenanceAtomsOf(id: IntegRecordId): readonly CfcAtom[] {
    const rec = this.#internalRecordOf(id);
    return this.#decodeSlice(rec.provenance);
  }

  /** Returns all carried atoms (`hereditary ∪ live(valueBound) ∪ provenance`). */
  atomsOf(
    id: IntegRecordId,
    liveContext?: LiveWitnessContext,
  ): readonly CfcAtom[] {
    const rec = this.#internalRecordOf(id);
    if (id === EMPTY_INTEG_ID) return [];
    const out: CfcAtom[] = [];
    for (let i = 0; i < rec.hereditary.length; i++) {
      out.push(this.#atomsById[rec.hereditary[i]]!);
    }
    for (const atom of this.valueBoundAtomsOf(id, liveContext)) {
      out.push(atom);
    }
    for (let i = 0; i < rec.provenance.length; i++) {
      out.push(this.#atomsById[rec.provenance[i]]!);
    }
    return out;
  }

  /**
   * CFC transition 1 (`exactCopy`): preserves `hereditary`, `valueBound`, and
   * `provenance` unchanged.
   */
  exactCopy(id: IntegRecordId): IntegRecordId {
    this.#assertKnownRecordId(id);
    return id;
  }

  /**
   * CFC transition 2 (`projectGraphIr`, §8.3): keeps `hereditary` and
   * scope-projected `valueBound`, and drops `provenance`.
   */
  projectGraphIr(
    id: IntegRecordId,
    allowedValueBoundPred?: (atom: CfcAtom, atomId: number) => boolean,
  ): IntegRecordId {
    const rec = this.#internalRecordOf(id);
    if (id === EMPTY_INTEG_ID) return EMPTY_INTEG_ID;
    if (allowedValueBoundPred === undefined) {
      if (rec.provenance.length === 0) return id;
      const cached = this.#projectCache.get(id);
      if (cached !== undefined) return cached;
      const projected = this.#internSortedSlices(
        rec.hereditary,
        rec.valueBound,
        EMPTY_U32,
      );
      this.#projectCache.set(id, projected);
      return projected;
    }
    const keptIds: number[] = [];
    for (let i = 0; i < rec.valueBound.length; i++) {
      const atomId = rec.valueBound[i];
      if (allowedValueBoundPred(this.#atomsById[atomId]!, atomId)) {
        keptIds.push(atomId);
      }
    }
    const keptValueBound = keptIds.length === rec.valueBound.length
      ? rec.valueBound
      : sortedUniqueU32(keptIds);
    return this.#internSortedSlices(rec.hereditary, keptValueBound, EMPTY_U32);
  }

  /**
   * CFC transition 3 (`transformValue`): intersects `hereditary` across a
   * non-empty input set (empty inputs -> `EMPTY_INTEG_ID`) and drops all
   * `valueBound` and `provenance` atoms.
   */
  transformValue(inputs: readonly IntegRecordId[]): IntegRecordId {
    if (inputs.length === 0) {
      return EMPTY_INTEG_ID;
    }
    for (const inputId of inputs) {
      this.#assertKnownRecordId(inputId);
      if (inputId === EMPTY_INTEG_ID) {
        return EMPTY_INTEG_ID;
      }
    }
    const dedupedIds = sortedUniqueU32(inputs);
    if (dedupedIds.length === 1) {
      const only = this.#recordsById[dedupedIds[0]];
      if (only.hereditary.length === 0) return EMPTY_INTEG_ID;
      if (only.valueBound.length === 0 && only.provenance.length === 0) {
        return only.id;
      }
      return this.#internSortedSlices(only.hereditary, EMPTY_U32, EMPTY_U32);
    }
    const cacheKey = dedupedIds.join(",");
    const cached = this.#transformCache.get(cacheKey);
    if (cached !== undefined) {
      return cached;
    }
    let acc = this.#recordsById[dedupedIds[0]].hereditary;
    for (let i = 1; i < dedupedIds.length && acc.length > 0; i++) {
      acc = intersectSortedU32(
        acc,
        this.#recordsById[dedupedIds[i]].hereditary,
      );
    }
    const result = this.#internSortedSlices(acc, EMPTY_U32, EMPTY_U32);
    this.#transformCache.set(cacheKey, result);
    return result;
  }

  /**
   * CFC transition 4 (`meetBranchPc`, §3.4): intersects `hereditary`,
   * `valueBound`, and `provenance` pairwise with `O(1)` memoization.
   */
  meetBranchPc(a: IntegRecordId, b: IntegRecordId): IntegRecordId {
    this.#assertKnownRecordId(a);
    this.#assertKnownRecordId(b);
    if (a === EMPTY_INTEG_ID || b === EMPTY_INTEG_ID) return EMPTY_INTEG_ID;
    if (a === b) return a;
    const minId = a < b ? a : b;
    const maxId = a < b ? b : a;
    if (maxId < PAIR_PACK_BASE) {
      const packed = minId * PAIR_PACK_BASE + maxId;
      const cached = this.#meetCache.get(packed);
      if (cached !== undefined) return cached;
      const met = this.#computeMeet(minId, maxId);
      this.#meetCache.set(packed, met);
      return met;
    }
    const overflowKey = `${minId}:${maxId}`;
    const cached = this.#meetOverflowCache.get(overflowKey);
    if (cached !== undefined) return cached;
    const met = this.#computeMeet(minId, maxId);
    this.#meetOverflowCache.set(overflowKey, met);
    return met;
  }

  /**
   * Checks whether `hereditary ∪ live(valueBound)` of `integId` satisfies
   * every requirement in `requiredAtoms` (supports exact string atoms in
   * `O(log N)`, `AtomPattern` matching, `atomEntails`, and `Concept` trust
   * guards). `provenance` atoms never satisfy integrity floors.
   */
  satisfiesRequiredFloor(
    integId: IntegRecordId,
    requiredAtoms: readonly CfcAtom[],
    liveContext?: LiveWitnessContext,
  ): boolean {
    const rec = this.#internalRecordOf(integId);
    if (requiredAtoms.length === 0) return true;
    const registry = liveContext?.witnessRegistry ?? this.#witnessRegistry;
    const liveValueIds: number[] = [];
    if (
      liveContext !== undefined &&
      liveContext.entityKey.length > 0 &&
      registry !== undefined
    ) {
      for (let i = 0; i < rec.valueBound.length; i++) {
        const atomId = rec.valueBound[i];
        if (
          registry.isValid(
            liveContext.entityKey,
            liveContext.slotId,
            atomId,
            liveContext.currentSlotWriteSeq,
          )
        ) {
          liveValueIds.push(atomId);
        }
      }
    }
    if (rec.hereditary.length === 0 && liveValueIds.length === 0) {
      return false;
    }
    let decodedLivePool: CfcAtom[] | undefined;
    let nonConceptLivePool: CfcAtom[] | undefined;
    const getLivePool = (): CfcAtom[] => {
      if (decodedLivePool !== undefined) return decodedLivePool;
      decodedLivePool = [];
      for (let i = 0; i < rec.hereditary.length; i++) {
        decodedLivePool.push(this.#atomsById[rec.hereditary[i]]!);
      }
      for (const atomId of liveValueIds) {
        decodedLivePool.push(this.#atomsById[atomId]!);
      }
      return decodedLivePool;
    };
    const getNonConceptLivePool = (): CfcAtom[] => {
      if (nonConceptLivePool !== undefined) return nonConceptLivePool;
      nonConceptLivePool = getLivePool().filter((atom) =>
        !(isObjectOrArray(atom) &&
          (atom as { type?: unknown }).type === CFC_ATOM_TYPE.Concept)
      );
      return nonConceptLivePool;
    };
    for (const required of requiredAtoms) {
      const concept = parseConceptGuard(required);
      if (concept !== undefined) {
        if (
          concept.uri === undefined ||
          liveContext?.trustResolver === undefined ||
          !liveContext.trustResolver.conceptSatisfied(
            concept.uri,
            getNonConceptLivePool(),
            liveContext.actingPrincipal,
          )
        ) {
          return false;
        }
        continue;
      }
      if (typeof required === "string") {
        const reqId = this.#lookupAtomId(`s:${required}`, required);
        if (reqId === undefined) return false;
        const inHereditary = containsSortedU32(rec.hereditary, reqId);
        const inLiveValue = !inHereditary && liveValueIds.includes(reqId);
        if (!inHereditary && !inLiveValue) {
          return false;
        }
        continue;
      }
      const pool = getLivePool();
      const matched = pool.some((actual) =>
        matchAtomPattern(required as AtomPattern, actual) !== null ||
        atomEntails(actual, required)
      );
      if (!matched) {
        return false;
      }
    }
    return true;
  }

  /**
   * Exports all interned integrity atoms and `IntegRecord` slices so durable
   * stores can persist and reload dynamic records across restarts.
   */
  exportCatalog(): {
    readonly atoms: readonly {
      readonly id: number;
      readonly atom: CfcAtom;
      readonly propagationClass: IntegrityPropagationClass;
    }[];
    readonly records: readonly {
      readonly id: IntegRecordId;
      readonly hereditary: readonly number[];
      readonly valueBound: readonly number[];
      readonly provenance: readonly number[];
    }[];
  } {
    const atoms: {
      readonly id: number;
      readonly atom: CfcAtom;
      readonly propagationClass: IntegrityPropagationClass;
    }[] = [];
    for (let id = 1; id < this.#atomsById.length; id++) {
      atoms.push({
        id,
        atom: this.#atomsById[id]!,
        propagationClass: this.#atomClassesById[id],
      });
    }
    const records: {
      readonly id: IntegRecordId;
      readonly hereditary: readonly number[];
      readonly valueBound: readonly number[];
      readonly provenance: readonly number[];
    }[] = [];
    for (let id = 1; id < this.#recordsById.length; id++) {
      const rec = this.#recordsById[id];
      records.push({
        id,
        hereditary: [...rec.hereditary],
        valueBound: [...rec.valueBound],
        provenance: [...rec.provenance],
      });
    }
    return { atoms, records };
  }

  /**
   * Restores interned integrity atoms and `IntegRecord` slices exported by
   * `exportCatalog()` at their original numeric IDs.
   */
  importCatalog(catalog: {
    readonly atoms: readonly {
      readonly id: number;
      readonly atom: CfcAtom;
      readonly propagationClass: IntegrityPropagationClass;
    }[];
    readonly records: readonly {
      readonly id: IntegRecordId;
      readonly hereditary: readonly number[];
      readonly valueBound: readonly number[];
      readonly provenance: readonly number[];
    }[];
  }): void {
    const atomIdMap = new Map<number, number>();
    const sortedAtoms = [...catalog.atoms].sort((a, b) => a.id - b.id);
    for (const entry of sortedAtoms) {
      if (entry.id < 1) continue;
      while (this.#atomsById.length < entry.id) {
        const padId = this.#atomsById.length;
        this.internAtom(`cfc-catalog-atom-pad:${padId}`, "value-bound");
      }
      const actualId = this.internAtom(entry.atom, entry.propagationClass);
      atomIdMap.set(entry.id, actualId);
    }

    const remapSlice = (raw: readonly number[]): Uint32Array =>
      sortedUniqueU32(
        raw
          .map((oldId) => atomIdMap.get(oldId) ?? oldId)
          .filter((id) => id >= 1 && id < this.#atomsById.length),
      );

    const sortedRecords = [...catalog.records].sort((a, b) => a.id - b.id);
    for (const rec of sortedRecords) {
      if (rec.id <= EMPTY_INTEG_ID) continue;
      while (this.#recordsById.length < rec.id) {
        const padId = this.#recordsById.length;
        this.internRecord({ valueBound: [`cfc-catalog-rec-pad:${padId}`] });
      }
      if (rec.id < this.#recordsById.length) {
        continue;
      }
      const internedId = this.#internSortedSlices(
        remapSlice(rec.hereditary),
        remapSlice(rec.valueBound),
        remapSlice(rec.provenance),
      );
      if (internedId !== rec.id) {
        const existing = this.#recordsById[internedId];
        this.#recordsById.push(
          Object.freeze({
            id: rec.id,
            hereditary: existing.hereditary,
            valueBound: existing.valueBound,
            provenance: existing.provenance,
          }),
        );
      }
    }
  }

  /** Helper for `meetBranchPc()`, intersecting all three sorted slices. */
  #computeMeet(a: IntegRecordId, b: IntegRecordId): IntegRecordId {
    const recA = this.#recordsById[a];
    const recB = this.#recordsById[b];
    return this.#internSortedSlices(
      intersectSortedU32(recA.hereditary, recB.hereditary),
      intersectSortedU32(recA.valueBound, recB.valueBound),
      intersectSortedU32(recA.provenance, recB.provenance),
    );
  }

  /** Helper that interns a triple of already-sorted, unique `Uint32Array`s. */
  #internSortedSlices(
    hereditary: Uint32Array,
    valueBound: Uint32Array,
    provenance: Uint32Array,
  ): IntegRecordId {
    const key = recordSliceKey(hereditary, valueBound, provenance);
    const existing = this.#idBySliceKey.get(key);
    if (existing !== undefined) {
      return existing;
    }
    const id = this.#recordsById.length;
    const record: IntegRecord = Object.freeze({
      id,
      hereditary,
      valueBound,
      provenance,
    });
    this.#recordsById.push(record);
    this.#idBySliceKey.set(key, id);
    return id;
  }

  /** Helper resolving `atom` by canonical key with structural collision check. */
  #lookupAtomId(key: string, atom: CfcAtom): number | undefined {
    const bucket = this.#atomIdsByKey.get(key);
    if (bucket === undefined) return undefined;
    for (const id of bucket) {
      if (typeof atom === "string") {
        if (this.#atomsById[id] === atom) return id;
      } else if (deepEqual(this.#atomsById[id], atom)) {
        return id;
      }
    }
    return undefined;
  }

  /** Helper decoding a `Uint32Array` slice into its `CfcAtom` array. */
  #decodeSlice(slice: Uint32Array): CfcAtom[] {
    const out: CfcAtom[] = [];
    for (let i = 0; i < slice.length; i++) {
      out.push(this.#atomsById[slice[i]]!);
    }
    return out;
  }

  /** Validates that `atomId` was interned in this table. */
  #assertKnownAtomId(atomId: number): void {
    if (
      !Number.isInteger(atomId) || atomId < 1 ||
      atomId >= this.#atomsById.length
    ) {
      throw new RangeError(`Unknown integrity atomId: ${atomId}`);
    }
  }

  /** Helper returning the backing frozen `IntegRecord` without copying slices. */
  #internalRecordOf(id: IntegRecordId): IntegRecord {
    this.#assertKnownRecordId(id);
    return this.#recordsById[id];
  }

  /** Validates that `id` was interned in this table. */
  #assertKnownRecordId(id: IntegRecordId): void {
    if (
      !Number.isInteger(id) || id < 0 || id >= this.#recordsById.length
    ) {
      throw new RangeError(`Unknown IntegRecordId: ${id}`);
    }
  }
}
