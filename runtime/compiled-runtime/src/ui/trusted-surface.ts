/**
 * Host chrome verification (`TrustedSurfaceHostChrome`) and `< 50 µs` live
 * point-witness read-cone verification (`TrustedSurfaceVerifier`) for
 * `<TrustedSurface>` actions (§5.4).
 */

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import { utf8Compare } from "@commonfabric/text/utf8";

import type { SpaceSecurityPlane } from "../store/mod.ts";
import type {
  ConfClassId,
  ContentDigest,
  IntegRecordId,
  RelationId,
  ScalarValue,
  SeqNo,
  SlotId,
  StoredTuple,
  TupleSlotMeta,
  TupleStore,
  WorkCounters,
} from "../types.ts";
import { ByteWriter, isCapabilityRef } from "../vm/mod.ts";

/** Minimum human-presence dwell duration before gesture acceptance (`300 ms`). */
export const MIN_TRUSTED_SURFACE_DWELL_MS = 300;

/** Maximum short-intent freshness window at commit (`5 s`, CFC §6.4.4). */
export const MAX_SHORT_INTENT_AGE_SEC = 5;

/** Bounded guard-ring retention window for non-disclosed reachability (`15 min`). */
export const MAX_GUARD_RING_WINDOW_SEC = 900;

const BIDI_CONTROL_REGEX = /[\u202A-\u202E\u2066-\u2069\u200E\u200F\u061C]/g;

/** Strips Unicode BiDi control characters from displayed text. */
export function stripBidiControlChars(text: string): string {
  return text.replace(BIDI_CONTROL_REGEX, "");
}

/** Error thrown when `<TrustedSurface>` source, guard, or chrome rules fail. */
export class TrustedSurfaceIntegrityError extends Error {
  /** Constructs an instance describing the surface integrity failure. */
  constructor(message: string) {
    super(message);
    this.name = "TrustedSurfaceIntegrityError";
  }
}

/** Error thrown when a disclosed or bound slot mutated since `renderSeq`. */
export class StaleDisclosureConflictError extends Error {
  /** Constructs an instance describing the stale disclosure conflict. */
  constructor(message: string) {
    super(message);
    this.name = "StaleDisclosureConflictError";
  }
}

/** Error thrown when a single-use gesture nonce is replayed or rewrapped. */
export class DuplicateGestureConsumptionError extends Error {
  /** Constructs an instance describing the duplicate gesture consumption. */
  constructor(message: string) {
    super(message);
    this.name = "DuplicateGestureConsumptionError";
  }
}

/** Error thrown when short-intent freshness (§6.4.4) or receipts expire. */
export class StaleGestureFreshnessError extends Error {
  /** Constructs an instance describing the expired gesture or receipt. */
  constructor(message: string) {
    super(message);
    this.name = "StaleGestureFreshnessError";
  }
}

/** Error thrown when plan endorsement, ACL, policy, or grant checks fail. */
export class TrustedSurfacePolicyError extends Error {
  /** Constructs an instance describing the failed policy/epoch check. */
  constructor(message: string) {
    super(message);
    this.name = "TrustedSurfacePolicyError";
  }
}

/** Role of a slot inside the `<TrustedSurface>` point-witness read cone. */
export type TrustedSlotRole =
  | "disclosed"
  | "bound-arg"
  | "authorship"
  | "picker-option";

/** Pointer identifying a single slot verified at `head` by `TupleStore`. */
export interface TrustedSlotTarget {
  /** Owning relation ID. */
  readonly relationId: RelationId;

  /** Canonical primary key. */
  readonly primaryKey: string;

  /** Slot index within the tuple. */
  readonly slotId: SlotId;

  /** Role in disclosure, bound arguments, authorship text, or picker UI. */
  readonly slotRole: TrustedSlotRole;

  /** Optional user partition DID when reading from `.uhot`. */
  readonly userPartitionDid?: string;
}

/** Snapshot of one slot included in canonical `disclosureDigest` hashing. */
export interface DisclosedSlotSnapshot {
  /** Target pointer. */
  readonly target: TrustedSlotTarget;

  /** Slot value (`string` values are BiDi-stripped prior to hashing). */
  readonly value: ScalarValue;

  /** Effective slot confidentiality class. */
  readonly confId: ConfClassId;

  /** Effective slot integrity record. */
  readonly integId: IntegRecordId;

  /** Statement issuer DID, if applicable. */
  readonly issuerDid?: string;

  /** Writer bundle digest, if applicable. */
  readonly writerPlanHash?: ContentDigest;
}

/** Mapping from action argument name to its authoritative backing slot. */
export interface BoundArgumentSpec {
  /** Argument name passed to the verified action handler. */
  readonly argName: string;

  /** Backing relation ID. */
  readonly relationId: RelationId;

  /** Backing tuple primary key. */
  readonly primaryKey: string;

  /** Backing slot index. */
  readonly slotId: SlotId;

  /** Optional user partition DID. */
  readonly userPartitionDid?: string;
}

/** Visual integrity & chrome properties checked before signing a gesture. */
export interface TrustedChromeVisualState {
  /** Host chrome mode: top-layer `<dialog>` or inline `<UiAction>`. */
  readonly chromeMode: "modal-dialog" | "inline-action";

  /** Whether the DOM event carried `event.isTrusted === true`. */
  readonly isTrusted: boolean;

  /** Dwell duration in milliseconds since surface mount/reveal (`>= 300`). */
  readonly dwellMs: number;

  /** Computed CSS opacity (`1` required). */
  readonly opacity: number;

  /** Whether any ancestor applies CSS `transform` or `filter` (`false` required). */
  readonly hasAncestorTransformOrFilter: boolean;

  /** Whether the bounding box was stationary over the dwell window (`true`). */
  readonly boundingRectStationary: boolean;

  /** Required `true` when `chromeMode === "modal-dialog"`. */
  readonly isTopLayerDialog?: boolean;
}

/** Input validated by `TrustedSurfaceHostChrome.renderAndAttest()`. */
export interface RenderTrustedSurfaceInput {
  /** Verified `PlanBundle` digest. */
  readonly planHash: ContentDigest;

  /** Surface identifier within the bundle. */
  readonly surfaceId: string;

  /** Data origin (`"confirmed"` required; `"optimistic"` is forbidden). */
  readonly sourceState: "confirmed" | "optimistic";

  /** Security guard scope (`"space"` or `"user"` required; `"session"` forbidden). */
  readonly guardScope: "space" | "user" | "session";

  /** Whether any `<cf-iframe>` sits inside the surface (`false` required). */
  readonly containsIframe: boolean;

  /** Visual integrity & chrome state at gesture time. */
  readonly visualState: TrustedChromeVisualState;

  /** Monotonic sequence at which the surface was rendered. */
  readonly renderSeq: SeqNo;

  /** Coarse timestamp at render time (seconds). */
  readonly renderTimeSec?: number;

  /** Coarse timestamp when the human gesture fired (seconds). */
  readonly gestureTimeSec: number;

  /** Acting principal DID. */
  readonly actorDid: string;

  /** Policy epoch observed at render time. */
  readonly policyEpoch: number;

  /** Grant epoch observed at render time. */
  readonly grantEpoch: number;

  /** Unique single-use gesture nonce (CFC §§6.2–6.5). */
  readonly gestureNonce: string;

  /** Disclosed, bound-arg, authorship, and picker slots. */
  readonly disclosedSlots: readonly DisclosedSlotSnapshot[];

  /** Empty-mounted user-typed input slot values (`UserInput<T>`). */
  readonly userInputValues?: Readonly<Record<string, string>>;

  /** `<UiPicker>` row keys disclosed to the user. */
  readonly pickerRowKeys?: readonly string[];

  /** Bound argument mappings resolved authoritatively at `head`. */
  readonly boundArgumentSpecs?: readonly BoundArgumentSpec[];

  /** Optional client-reported bound args (ignored by server verification). */
  readonly clientClaimedBoundArgs?: Readonly<Record<string, ScalarValue>>;

  /** Optional non-disclosed guard identifiers relied upon by the surface. */
  readonly nonDisclosedGuardIds?: readonly string[];

  /** Optional WebAuthn hardware human-presence assertion over `disclosureDigest`. */
  readonly webAuthnAssertion?: WebAuthnGestureAssertion;
}

/** WebAuthn hardware human-presence assertion bound to `disclosureDigest`. */
export interface WebAuthnGestureAssertion {
  /** WebAuthn credential identifier. */
  readonly credentialId: string;

  /** Digest bound inside the WebAuthn challenge (`=== disclosureDigest`). */
  readonly challengeDigest: ContentDigest;

  /** Hex-encoded authenticator data bytes. */
  readonly authenticatorDataHex: string;

  /** Hex-encoded hardware signature bytes. */
  readonly signatureHex: string;
}

/** Attestation produced by `TrustedSurfaceHostChrome` for server verification. */
export interface SignedGestureAttestation {
  /** Unique attestation identifier. */
  readonly attestationId: string;

  /** Single-use gesture event nonce (CFC §§6.2–6.5). */
  readonly gestureNonce: string;

  /** Endorsed `PlanBundle` digest. */
  readonly planHash: ContentDigest;

  /** Surface identifier. */
  readonly surfaceId: string;

  /** Render sequence number against which `lastSlotWriteSeq <= renderSeq` holds. */
  readonly renderSeq: SeqNo;

  /** Coarse render timestamp (seconds). */
  readonly renderTimeSec?: number;

  /** Coarse gesture timestamp (seconds). */
  readonly gestureTimeSec: number;

  /** Policy epoch captured at disclosure. */
  readonly policyEpoch: number;

  /** Grant epoch captured at disclosure. */
  readonly grantEpoch: number;

  /** Authenticated acting principal DID. */
  readonly actorDid: string;

  /** Verified host chrome mode. */
  readonly chromeMode: "modal-dialog" | "inline-action";

  /** Canonical BLAKE3 digest over surface, disclosed slots, inputs, and picker keys. */
  readonly disclosureDigest: ContentDigest;

  /** Point-witness slot targets verified at `head`. */
  readonly disclosedTargets: readonly TrustedSlotTarget[];

  /** BiDi-stripped user input slot values. */
  readonly userInputValues: Readonly<Record<string, string>>;

  /** Ordered picker row keys. */
  readonly pickerRowKeys: readonly string[];

  /** Bound argument source slot pointers. */
  readonly boundArgumentSpecs: readonly BoundArgumentSpec[];

  /** Untrusted client bound args (server recomputes from `TupleStore`). */
  readonly clientClaimedBoundArgs?: Readonly<Record<string, ScalarValue>>;

  /** Non-disclosed guard identifiers checked against the 15-min guard ring. */
  readonly nonDisclosedGuardIds: readonly string[];

  /** Sanitized display texts (BiDi control characters stripped). */
  readonly sanitizedTexts: readonly string[];

  /** Optional WebAuthn step-up assertion. */
  readonly webAuthnAssertion?: WebAuthnGestureAssertion;
}

/** Foreign-space watermark receipt verified via §8.2.5 `VerifyReceiptFresh`. */
export interface ForeignSpaceReceipt {
  /** Remote space DID. */
  readonly spaceDid: string;

  /** Remote sequence number attested by the receipt. */
  readonly remoteSeq: SeqNo;

  /** Epoch second when the receipt was verified. */
  readonly verifiedAtSec: number;

  /** Optional explicit revocation/invalidation flag. */
  readonly invalidated?: boolean;
}

/** Non-disclosed reachability guard entry held in the bounded `15 min` ring. */
export interface NonDisclosedGuardEvent {
  /** Guard identifier. */
  readonly guardId: string;

  /** Commit sequence at which this guard was invalidated. */
  readonly invalidatedAtSeq: SeqNo;

  /** Coarse epoch second of invalidation. */
  readonly invalidatedAtSec: number;
}

/** Input passed to `TrustedSurfaceVerifier.verifyGestureAtHead()`. */
export interface VerifyGestureAtHeadInput {
  /** Signed attestation emitted by host chrome. */
  readonly attestation: SignedGestureAttestation;

  /** Authoritative `TupleStore` queried at `head`. */
  readonly store: TupleStore;

  /** Coarse server commit timestamp (seconds). */
  readonly commitTimeSec: number;

  /** Current live policy epoch at `head`. */
  readonly livePolicyEpoch: number;

  /** Current live grant epoch at `head`. */
  readonly liveGrantEpoch: number;

  /** Set of endorsed `PlanBundle` digests (if omitted, all plans endorsed). */
  readonly endorsedPlanHashes?: ReadonlySet<ContentDigest>;

  /** Optional `SpaceSecurityPlane` checking live ACLs and grants. */
  readonly securityPlane?: SpaceSecurityPlane;

  /** Optional required ACL role in `securityPlane`. */
  readonly requiredRole?: string;

  /** Optional grant IDs that must currently be active in `securityPlane`. */
  readonly requiredGrantIds?: readonly string[];

  /** Optional foreign-space receipts checked via §8.2.5 `VerifyReceiptFresh`. */
  readonly foreignReceipts?: readonly ForeignSpaceReceipt[];

  /** Optional custom §8.2.5 `VerifyReceiptFresh` callback. */
  readonly verifyReceiptFresh?: (
    receipt: ForeignSpaceReceipt,
    commitTimeSec: number,
  ) => boolean;

  /** Optional WebAuthn step-up requirement flag. */
  readonly requireWebAuthnStepUp?: boolean;

  /** Optional WebAuthn signature verifier callback. */
  readonly verifyWebAuthnSignature?: (
    assertion: WebAuthnGestureAssertion,
    disclosureDigest: ContentDigest,
  ) => boolean;

  /** Maximum short-intent age in seconds (`5` default, §6.4.4). */
  readonly maxIntentAgeSec?: number;

  /** Optional deterministic work counters accumulator. */
  readonly counters?: WorkCounters;
}

/** Verified outcome returned from `TrustedSurfaceVerifier.verifyGestureAtHead()`. */
export interface VerifyGestureAtHeadResult {
  /** Always `true` on return (failures throw typed errors). */
  readonly verified: true;

  /** Verified attestation ID. */
  readonly attestationId: string;

  /** Consumed single-use gesture nonce. */
  readonly gestureNonce: string;

  /** Recomputed canonical BLAKE3 `disclosureDigest`. */
  readonly disclosureDigest: ContentDigest;

  /** Authoritative bound arguments recomputed directly from `TupleStore`. */
  readonly verifiedBoundArgs: Readonly<Record<string, ScalarValue>>;

  /** Server verification duration in microseconds (`< 50 µs`). */
  readonly verificationLatencyUs: number;
}

function writeScalarCanonical(w: ByteWriter, value: ScalarValue): void {
  if (value === null) {
    w.writeU8(0);
    return;
  }
  if (typeof value === "boolean") {
    w.writeU8(1);
    w.writeU8(value ? 1 : 0);
    return;
  }
  if (typeof value === "number") {
    w.writeU8(2);
    w.writeF64(value);
    return;
  }
  if (typeof value === "bigint") {
    w.writeU8(3);
    w.writeStr(value.toString());
    return;
  }
  if (typeof value === "string") {
    w.writeU8(4);
    w.writeStr(stripBidiControlChars(value));
    return;
  }
  if (value instanceof Uint8Array) {
    w.writeU8(5);
    w.writeBytes(value);
    return;
  }
  if (isCapabilityRef(value)) {
    w.writeU8(6);
    w.writeStr(value.right);
    w.writeStr(value.targetSpaceDid);
    w.writeStr(value.handleId);
    w.writeStr(value.grantId ?? "");
    w.writeU32(value.linkConfId);
    w.writeU32(value.linkIntegId);
    return;
  }
  if (Array.isArray(value)) {
    w.writeU8(7);
    w.writeU32(value.length);
    for (const item of value) {
      writeScalarCanonical(w, item);
    }
    return;
  }
  w.writeU8(8);
  const entries = Object.entries(value).sort(([a], [b]) => utf8Compare(a, b));
  w.writeU32(entries.length);
  for (const [k, v] of entries) {
    w.writeStr(k);
    writeScalarCanonical(w, v);
  }
}

/**
 * Computes the canonical BLAKE3 `disclosureDigest` over `(planHash, surfaceId,
 * disclosedSlotsWithLabelsAndProvenance, userInputSlots, pickerRowKeys)`.
 */
export function computeDisclosureDigest(input: {
  readonly planHash: ContentDigest;
  readonly surfaceId: string;
  readonly disclosedSlots: readonly DisclosedSlotSnapshot[];
  readonly userInputValues: Readonly<Record<string, string>>;
  readonly pickerRowKeys: readonly string[];
}): ContentDigest {
  const w = new ByteWriter(512);
  w.writeStr(input.planHash);
  w.writeStr(input.surfaceId);

  const sortedSlots = [...input.disclosedSlots].sort((a, b) => {
    const roleCmp = utf8Compare(a.target.slotRole, b.target.slotRole);
    if (roleCmp !== 0) return roleCmp;
    if (a.target.relationId !== b.target.relationId) {
      return a.target.relationId - b.target.relationId;
    }
    const pkCmp = utf8Compare(a.target.primaryKey, b.target.primaryKey);
    if (pkCmp !== 0) return pkCmp;
    return a.target.slotId - b.target.slotId;
  });

  w.writeU32(sortedSlots.length);
  for (const slot of sortedSlots) {
    w.writeStr(slot.target.slotRole);
    w.writeU32(slot.target.relationId);
    w.writeStr(slot.target.primaryKey);
    w.writeU32(slot.target.slotId);
    w.writeU32(slot.confId);
    w.writeU32(slot.integId);
    w.writeStr(slot.issuerDid ?? "");
    w.writeStr(slot.writerPlanHash ?? "");
    writeScalarCanonical(w, slot.value);
  }

  const inputEntries = Object.entries(input.userInputValues).sort(([a], [b]) =>
    utf8Compare(a, b)
  );
  w.writeU32(inputEntries.length);
  for (const [k, v] of inputEntries) {
    w.writeStr(k);
    w.writeStr(stripBidiControlChars(v));
  }

  const sortedPicker = [...input.pickerRowKeys].sort(utf8Compare);
  w.writeU32(sortedPicker.length);
  for (const key of sortedPicker) {
    w.writeStr(key);
  }

  return `blake3:${bytesToHex(blake3(w.toUint8Array(), { dkLen: 32 }))}`;
}

function findSlotMeta(
  tuple: StoredTuple,
  slotId: SlotId,
): TupleSlotMeta | undefined {
  const direct = tuple.slots[slotId];
  if (direct !== undefined && direct.slotId === slotId) {
    return direct;
  }
  for (let i = 0; i < tuple.slots.length; i++) {
    if (tuple.slots[i].slotId === slotId) {
      return tuple.slots[i];
    }
  }
  return undefined;
}

/**
 * Host chrome builder enforcing `<TrustedSurface>` source, guard, BiDi,
 * dwell (`>= 300 ms`), visual integrity, and canonical BLAKE3
 * `SignedGestureAttestation` generation.
 */
export class TrustedSurfaceHostChrome {
  #nextAttestationId = 1;

  //
  // Instance members
  //

  /**
   * Validates render origin and chrome visual integrity, strips Unicode BiDi
   * control characters, and produces a `SignedGestureAttestation`.
   */
  renderAndAttest(input: RenderTrustedSurfaceInput): SignedGestureAttestation {
    if (input.sourceState === "optimistic") {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> cannot render from optimistic pending_ring state",
      );
    }
    if (input.guardScope === "session") {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> cannot depend on session-scoped security guards",
      );
    }
    if (input.containsIframe) {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> cannot contain a <cf-iframe> descendant",
      );
    }

    const v = input.visualState;
    if (v.chromeMode === "modal-dialog" && v.isTopLayerDialog !== true) {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> modal chrome must sit in top-layer <dialog>",
      );
    }
    if (!v.isTrusted) {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> requires trusted user gesture (isTrusted === true)",
      );
    }
    if (v.dwellMs < MIN_TRUSTED_SURFACE_DWELL_MS) {
      throw new TrustedSurfaceIntegrityError(
        `<TrustedSurface> dwell (${v.dwellMs} ms) is below minimum ${MIN_TRUSTED_SURFACE_DWELL_MS} ms`,
      );
    }
    if (v.opacity !== 1) {
      throw new TrustedSurfaceIntegrityError(
        `<TrustedSurface> requires opacity === 1, got ${v.opacity}`,
      );
    }
    if (v.hasAncestorTransformOrFilter) {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> forbids CSS transform or filter on any ancestor",
      );
    }
    if (!v.boundingRectStationary) {
      throw new TrustedSurfaceIntegrityError(
        "<TrustedSurface> requires stationary bounding rect during dwell",
      );
    }

    const sanitizedTexts: string[] = [];
    const sanitizedSlots: DisclosedSlotSnapshot[] = input.disclosedSlots.map(
      (slot) => {
        if (typeof slot.value === "string") {
          const clean = stripBidiControlChars(slot.value);
          sanitizedTexts.push(clean);
          return { ...slot, value: clean };
        }
        return slot;
      },
    );

    const sanitizedInputs: Record<string, string> = {};
    for (const [k, val] of Object.entries(input.userInputValues ?? {})) {
      const clean = stripBidiControlChars(val);
      sanitizedInputs[k] = clean;
      sanitizedTexts.push(clean);
    }

    const pickerRowKeys = [...(input.pickerRowKeys ?? [])];
    const disclosureDigest = computeDisclosureDigest({
      planHash: input.planHash,
      surfaceId: input.surfaceId,
      disclosedSlots: sanitizedSlots,
      userInputValues: sanitizedInputs,
      pickerRowKeys,
    });

    if (
      input.webAuthnAssertion !== undefined &&
      input.webAuthnAssertion.challengeDigest !== disclosureDigest
    ) {
      throw new TrustedSurfaceIntegrityError(
        "WebAuthn assertion challengeDigest does not match disclosureDigest",
      );
    }

    const attestationId = `tsa_${this.#nextAttestationId++}`;
    return {
      attestationId,
      gestureNonce: input.gestureNonce,
      planHash: input.planHash,
      surfaceId: input.surfaceId,
      renderSeq: input.renderSeq,
      ...(input.renderTimeSec !== undefined
        ? { renderTimeSec: input.renderTimeSec }
        : {}),
      gestureTimeSec: input.gestureTimeSec,
      policyEpoch: input.policyEpoch,
      grantEpoch: input.grantEpoch,
      actorDid: input.actorDid,
      chromeMode: v.chromeMode,
      disclosureDigest,
      disclosedTargets: sanitizedSlots.map((s) => s.target),
      userInputValues: sanitizedInputs,
      pickerRowKeys,
      boundArgumentSpecs: input.boundArgumentSpecs ?? [],
      ...(input.clientClaimedBoundArgs !== undefined
        ? { clientClaimedBoundArgs: input.clientClaimedBoundArgs }
        : {}),
      nonDisclosedGuardIds: input.nonDisclosedGuardIds ?? [],
      sanitizedTexts,
      ...(input.webAuthnAssertion !== undefined
        ? { webAuthnAssertion: input.webAuthnAssertion }
        : {}),
    };
  }
}

/**
 * Server-side `< 50 µs` live point-witness read-cone verifier checking
 * `planHash` endorsement, live ACL/policy/grant epochs, §6.4.4 short-intent
 * freshness, §8.2.5 foreign receipts, `slot.lastSlotWriteSeq <= renderSeq` at
 * `head`, bound-argument recomputation, and single-use §§6.2–6.5 gesture
 * nonce consumption.
 */
export class TrustedSurfaceVerifier {
  readonly #consumedNonces = new Set<string>();
  readonly #guardRing = new Map<string, NonDisclosedGuardEvent>();

  //
  // Instance members
  //

  /** Number of single-use gesture nonces already consumed. */
  get consumedNonceCount(): number {
    return this.#consumedNonces.size;
  }

  /** Records a non-disclosed guard invalidation inside the 15-minute ring. */
  recordNonDisclosedGuardInvalidation(event: NonDisclosedGuardEvent): void {
    this.#guardRing.set(event.guardId, event);
    // Evict entries older than 15 minutes from the latest event timestamp.
    const cutoff = event.invalidatedAtSec - MAX_GUARD_RING_WINDOW_SEC;
    for (const [id, entry] of this.#guardRing) {
      if (entry.invalidatedAtSec < cutoff) {
        this.#guardRing.delete(id);
      }
    }
  }

  /**
   * Verifies `attestation` against live `store` state at `head` in `O(|cone|)`
   * (`< 50 µs` regardless of unrelated `headSeq` advances), recomputing bound
   * arguments from `TupleStore` and consuming `gestureNonce` atomically.
   */
  verifyGestureAtHead(
    input: VerifyGestureAtHeadInput,
  ): VerifyGestureAtHeadResult {
    const startNs = performance.now();
    const { attestation, store } = input;

    // 1. Plan endorsement check.
    if (
      input.endorsedPlanHashes !== undefined &&
      !input.endorsedPlanHashes.has(attestation.planHash)
    ) {
      throw new TrustedSurfacePolicyError(
        `Unendorsed planHash ${attestation.planHash}`,
      );
    }

    // 2. Live ACL, policy, and grant epoch checks at head.
    if (attestation.policyEpoch !== input.livePolicyEpoch) {
      throw new TrustedSurfacePolicyError(
        `Stale policyEpoch ${attestation.policyEpoch} !== ${input.livePolicyEpoch}`,
      );
    }
    if (attestation.grantEpoch !== input.liveGrantEpoch) {
      throw new TrustedSurfacePolicyError(
        `Stale grantEpoch ${attestation.grantEpoch} !== ${input.liveGrantEpoch}`,
      );
    }
    if (input.securityPlane !== undefined) {
      if (
        input.requiredRole !== undefined &&
        !input.securityPlane.isAuthorizedNow(
          attestation.actorDid,
          input.requiredRole,
        )
      ) {
        throw new TrustedSurfacePolicyError(
          `Principal ${attestation.actorDid} lacks live role ${input.requiredRole}`,
        );
      }
      for (const grantId of input.requiredGrantIds ?? []) {
        if (
          !input.securityPlane.isGrantAuthorizedNow(
            grantId,
            input.commitTimeSec,
          )
        ) {
          throw new TrustedSurfacePolicyError(
            `Grant ${grantId} is revoked or expired at commitTimeSec=${input.commitTimeSec}`,
          );
        }
      }
    }

    // 3. CFC §6.4.4 short-intent freshness window (<= 5 s).
    const maxAge = input.maxIntentAgeSec ?? MAX_SHORT_INTENT_AGE_SEC;
    const intentAge = input.commitTimeSec - attestation.gestureTimeSec;
    if (intentAge < 0 || intentAge > maxAge) {
      throw new StaleGestureFreshnessError(
        `Gesture age ${intentAge}s outside [0, ${maxAge}]s freshness window`,
      );
    }

    // 4. Foreign-space VerifyReceiptFresh watermarks (§8.2.5).
    for (const receipt of input.foreignReceipts ?? []) {
      const fresh = input.verifyReceiptFresh !== undefined
        ? input.verifyReceiptFresh(receipt, input.commitTimeSec)
        : !receipt.invalidated &&
          input.commitTimeSec - receipt.verifiedAtSec <= maxAge;
      if (!fresh) {
        throw new StaleGestureFreshnessError(
          `Foreign space receipt for ${receipt.spaceDid} is stale or invalidated`,
        );
      }
    }

    // 5. Optional WebAuthn hardware human-presence step-up verification.
    if (input.requireWebAuthnStepUp) {
      if (attestation.webAuthnAssertion === undefined) {
        throw new TrustedSurfaceIntegrityError(
          "WebAuthn step-up assertion is required for this surface",
        );
      }
      if (
        attestation.webAuthnAssertion.challengeDigest !==
          attestation.disclosureDigest
      ) {
        throw new TrustedSurfaceIntegrityError(
          "WebAuthn challengeDigest mismatch",
        );
      }
      if (
        input.verifyWebAuthnSignature !== undefined &&
        !input.verifyWebAuthnSignature(
          attestation.webAuthnAssertion,
          attestation.disclosureDigest,
        )
      ) {
        throw new TrustedSurfaceIntegrityError(
          "WebAuthn step-up signature verification failed",
        );
      }
    }

    // 6. Bounded 15-min guard ring check for non-disclosed reachability guards.
    if (attestation.nonDisclosedGuardIds.length > 0) {
      if (
        attestation.renderTimeSec !== undefined &&
        input.commitTimeSec - attestation.renderTimeSec >
          MAX_GUARD_RING_WINDOW_SEC
      ) {
        throw new StaleDisclosureConflictError(
          "Surface render exceeded 15-minute non-disclosed guard ring retention",
        );
      }
      for (const guardId of attestation.nonDisclosedGuardIds) {
        const invalidated = this.#guardRing.get(guardId);
        if (
          invalidated !== undefined &&
          invalidated.invalidatedAtSeq > attestation.renderSeq &&
          input.commitTimeSec - invalidated.invalidatedAtSec <=
            MAX_GUARD_RING_WINDOW_SEC
        ) {
          throw new StaleDisclosureConflictError(
            `Non-disclosed guard ${guardId} invalidated at seq=${invalidated.invalidatedAtSeq}`,
          );
        }
      }
    }

    // 7. Single-use gesture nonce check (CFC §§6.2-6.5).
    if (this.#consumedNonces.has(attestation.gestureNonce)) {
      throw new DuplicateGestureConsumptionError(
        `Gesture nonce ${attestation.gestureNonce} already consumed`,
      );
    }

    // 8. Live O(|cone|) point-witness verification at head + digest recompute.
    const tupleCache = new Map<string, StoredTuple>();
    const liveSnapshots: DisclosedSlotSnapshot[] = [];

    for (const target of attestation.disclosedTargets) {
      const tuple = this.#readCachedTuple(
        store,
        tupleCache,
        target.relationId,
        target.primaryKey,
        target.userPartitionDid,
        input.counters,
      );
      if (tuple === undefined) {
        throw new StaleDisclosureConflictError(
          `Disclosed tuple (${target.relationId}, ${target.primaryKey}) missing at head`,
        );
      }
      const slotMeta = findSlotMeta(tuple, target.slotId);
      if (slotMeta === undefined) {
        throw new StaleDisclosureConflictError(
          `Disclosed slot ${target.slotId} missing on (${target.relationId}, ${target.primaryKey})`,
        );
      }
      if (slotMeta.lastSlotWriteSeq > attestation.renderSeq) {
        throw new StaleDisclosureConflictError(
          `Slot (${target.relationId}, ${target.primaryKey}, ${target.slotId}) mutated at seq=${slotMeta.lastSlotWriteSeq} > renderSeq=${attestation.renderSeq}`,
        );
      }
      const val = tuple.values[target.slotId] ?? null;
      liveSnapshots.push({
        target,
        value: typeof val === "string" ? stripBidiControlChars(val) : val,
        confId: slotMeta.confId,
        integId: slotMeta.integId,
        ...(tuple.issuerDid !== undefined
          ? { issuerDid: tuple.issuerDid }
          : {}),
        ...(tuple.writerPlanHash !== undefined
          ? { writerPlanHash: tuple.writerPlanHash }
          : {}),
      });
    }

    const recomputedDigest = computeDisclosureDigest({
      planHash: attestation.planHash,
      surfaceId: attestation.surfaceId,
      disclosedSlots: liveSnapshots,
      userInputValues: attestation.userInputValues,
      pickerRowKeys: attestation.pickerRowKeys,
    });
    if (recomputedDigest !== attestation.disclosureDigest) {
      throw new StaleDisclosureConflictError(
        `Recomputed disclosureDigest ${recomputedDigest} !== ${attestation.disclosureDigest}`,
      );
    }

    // 9. Recompute bound action arguments directly from live TupleStore rows.
    const verifiedBoundArgs: Record<string, ScalarValue> = {};
    for (const spec of attestation.boundArgumentSpecs) {
      const tuple = this.#readCachedTuple(
        store,
        tupleCache,
        spec.relationId,
        spec.primaryKey,
        spec.userPartitionDid,
        input.counters,
      );
      if (tuple === undefined) {
        throw new StaleDisclosureConflictError(
          `Bound arg tuple (${spec.relationId}, ${spec.primaryKey}) missing at head`,
        );
      }
      const slotMeta = findSlotMeta(tuple, spec.slotId);
      if (
        slotMeta === undefined ||
        slotMeta.lastSlotWriteSeq > attestation.renderSeq
      ) {
        throw new StaleDisclosureConflictError(
          `Bound arg slot (${spec.relationId}, ${spec.primaryKey}, ${spec.slotId}) stale at head`,
        );
      }
      verifiedBoundArgs[spec.argName] = tuple.values[spec.slotId] ?? null;
    }

    // 10. Atomically consume single-use gesture nonce once all checks succeed.
    this.#consumedNonces.add(attestation.gestureNonce);
    const verificationLatencyUs = (performance.now() - startNs) * 1000;

    return {
      verified: true,
      attestationId: attestation.attestationId,
      gestureNonce: attestation.gestureNonce,
      disclosureDigest: recomputedDigest,
      verifiedBoundArgs,
      verificationLatencyUs,
    };
  }

  /** Helper caching point reads within one verification pass. */
  #readCachedTuple(
    store: TupleStore,
    cache: Map<string, StoredTuple>,
    relationId: RelationId,
    primaryKey: string,
    userPartitionDid: string | undefined,
    counters?: WorkCounters,
  ): StoredTuple | undefined {
    const cacheKey = `${relationId}|${userPartitionDid ?? ""}|${primaryKey}`;
    const hit = cache.get(cacheKey);
    if (hit !== undefined) {
      return hit;
    }
    const tuple = store.getTuple(relationId, primaryKey, {
      userPartitionDid,
      counters,
    });
    if (tuple !== undefined) {
      cache.set(cacheKey, tuple);
    }
    return tuple;
  }
}
