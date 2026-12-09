/**
 * Deterministic `of:fid1:<base64url>` opaque entity identity minting,
 * `CapabilityRef` construction and comparison, and CFC principal integrity
 * claim helpers shared across compiled Common Fabric patterns.
 */

import type { CfcAtom } from "@commonfabric/api/cfc";

import {
  EMPTY_INTEG_ID,
  type IntegRecordTable,
  PUBLIC_CONF_ID,
} from "../cfc/mod.ts";
import type {
  CapabilityRef,
  ConfClassId,
  IntegRecordId,
  StoredTuple,
} from "../types.ts";
import type { WasmCoreEngine } from "../vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const BASE64URL_ALPHABET =
  "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/** Options accepted by `makeEntityCapRef()`. */
export interface MakeEntityCapRefInput {
  /** Target space DID where the piece or cell resides. */
  readonly spaceDid: string;

  /** Canonical opaque entity ID (`of:fid1:...`) or address (`/...`). */
  readonly entityId: string;

  /** Capability right (`"read"` by default). */
  readonly right?: CapabilityRef["right"];

  /** Link confidentiality label (`PUBLIC_CONF_ID` by default). */
  readonly linkConfId?: ConfClassId;

  /** Link integrity record (`EMPTY_INTEG_ID` by default). */
  readonly linkIntegId?: IntegRecordId;

  /** Optional revocable capability grant identifier. */
  readonly grantId?: string;
}

/**
 * Encodes `bytes` as URL-safe Base64 without `=` padding (`43` characters for
 * a 32-byte BLAKE3 digest).
 */
export function encodeBase64UrlNoPad(bytes: Uint8Array): string {
  let out = "";
  const len = bytes.length;
  let i = 0;
  while (i + 2 < len) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8) | bytes[i + 2];
    out += BASE64URL_ALPHABET[(n >>> 18) & 63];
    out += BASE64URL_ALPHABET[(n >>> 12) & 63];
    out += BASE64URL_ALPHABET[(n >>> 6) & 63];
    out += BASE64URL_ALPHABET[n & 63];
    i += 3;
  }
  const rem = len - i;
  if (rem === 1) {
    const n = bytes[i] << 16;
    out += BASE64URL_ALPHABET[(n >>> 18) & 63];
    out += BASE64URL_ALPHABET[(n >>> 12) & 63];
  } else if (rem === 2) {
    const n = (bytes[i] << 16) | (bytes[i + 1] << 8);
    out += BASE64URL_ALPHABET[(n >>> 18) & 63];
    out += BASE64URL_ALPHABET[(n >>> 12) & 63];
    out += BASE64URL_ALPHABET[(n >>> 6) & 63];
  }
  return out;
}

/**
 * Mints a deterministic 43-character `of:fid1:<base64url>` opaque entity ID
 * from `(spaceDid, causeTag, opIdx)` via the WASM BLAKE3 core.
 */
export function mintEntityId(
  wasmEngine: WasmCoreEngine,
  spaceDid: string,
  causeTag: string,
  opIdx: number,
): string {
  const payload = TEXT_ENCODER.encode(`${spaceDid}\0${causeTag}\0${opIdx}`);
  const digest = wasmEngine.blake3Hash(payload);
  return `of:fid1:${encodeBase64UrlNoPad(digest)}`;
}

/**
 * Trims whitespace and strips any leading `"/"` from an address such as
 * `"/of:fid1:..."` so canonical entity IDs always take the form `"of:fid1:..."`.
 */
export function normalizeEntityId(addressOrId: string): string {
  const trimmed = addressOrId.trim();
  return trimmed.startsWith("/") ? trimmed.slice(1) : trimmed;
}

/** Returns `true` when `value` normalizes to an opaque `of:fid1:...` ID. */
export function isOpaqueEntityId(value: string): boolean {
  const normalized = normalizeEntityId(value);
  return normalized.startsWith("of:fid1:") && normalized.length > 8;
}

/**
 * Formats an opaque `of:fid1:...` entity ID into a compact display badge
 * (`"of:fid1:…<tail>"`).
 */
export function formatShortEntityBadge(
  entityId: string,
  tailChars = 8,
): string {
  const normalized = normalizeEntityId(entityId);
  if (!normalized.startsWith("of:fid1:")) {
    return normalized;
  }
  const body = normalized.slice("of:fid1:".length);
  if (body.length <= tailChars) {
    return normalized;
  }
  return `of:fid1:…${body.slice(-tailChars)}`;
}

/** Constructs a `CapabilityRef` targeting `(spaceDid, normalizeEntityId(entityId))`. */
export function makeEntityCapRef(input: MakeEntityCapRefInput): CapabilityRef {
  return {
    kind: "cap",
    right: input.right ?? "read",
    handleId: normalizeEntityId(input.entityId),
    targetSpaceDid: input.spaceDid,
    ...(input.grantId !== undefined ? { grantId: input.grantId } : {}),
    linkConfId: input.linkConfId ?? PUBLIC_CONF_ID,
    linkIntegId: input.linkIntegId ?? EMPTY_INTEG_ID,
  };
}

/**
 * Returns `true` when two `CapabilityRef`s designate the same target space,
 * handle identity, and optional grant.
 */
export function capRefEquals(
  a: CapabilityRef | undefined,
  b: CapabilityRef | undefined,
): boolean {
  if (a === undefined || b === undefined) {
    return false;
  }
  return a.targetSpaceDid === b.targetSpaceDid &&
    a.handleId === b.handleId &&
    a.grantId === b.grantId;
}

/**
 * Constructs the canonical `authored-by` integrity claim atom stamped by the
 * kernel onto records written during `principalDid`'s turn.
 */
export function authoredByAtom(principalDid: string): CfcAtom {
  return {
    kind: "authored-by",
    subject: principalDid,
  };
}

/**
 * Constructs the canonical `represents-principal` integrity claim atom stamped
 * onto a profile cell or participant record owned by `principalDid`.
 */
export function representsPrincipalAtom(principalDid: string): CfcAtom {
  return {
    kind: "represents-principal",
    subject: principalDid,
  };
}

/**
 * Constructs an `IsAdmin` integrity claim atom binding host/admin authority in
 * `spaceDid` to `hostPrincipalDid`.
 */
export function isAdminAtom(
  spaceDid: string,
  hostPrincipalDid: string,
): CfcAtom {
  return {
    kind: "is-admin",
    space: spaceDid,
    subject: hostPrincipalDid,
  };
}

/**
 * Extracts the unique principal `subject` of a two-key `{ kind, subject }`
 * integrity atom (`"authored-by"` or `"represents-principal"`) from
 * `integTable.atomsOf(integId)`, or `undefined` if absent or ambiguous.
 */
export function readPrincipalClaimFromInteg(
  integTable: IntegRecordTable,
  integId: IntegRecordId,
  kind: "authored-by" | "represents-principal",
): string | undefined {
  if (integId === EMPTY_INTEG_ID) {
    return undefined;
  }
  let matchedSubject: string | undefined;
  for (const atom of integTable.atomsOf(integId)) {
    if (
      typeof atom !== "object" ||
      atom === null ||
      Array.isArray(atom) ||
      !("kind" in atom) ||
      !("subject" in atom)
    ) {
      continue;
    }
    const keys = Object.keys(atom);
    if (keys.length !== 2) {
      continue;
    }
    const atomKind = atom.kind;
    const atomSubject = atom.subject;
    if (
      atomKind === kind &&
      typeof atomSubject === "string" &&
      atomSubject.length > 0
    ) {
      if (matchedSubject !== undefined && matchedSubject !== atomSubject) {
        return undefined;
      }
      matchedSubject = atomSubject;
    }
  }
  return matchedSubject;
}

/**
 * Records the maximum `IntegRecordId` observed on `tuple` and binds
 * `tuple.header.derivedIntegId` to `principalDid ?? tuple.issuerDid` for
 * cold-reopen `IntegRecordTable` hydration.
 */
export function recordTupleIntegPrincipal(
  tuple: StoredTuple,
  principalDid: string | undefined,
  principalByIntegId: Map<IntegRecordId, string>,
): IntegRecordId {
  let maxId = Math.max(
    tuple.header.declaredIntegId,
    tuple.header.derivedIntegId,
  );
  for (const s of tuple.slots) {
    if (s.integId > maxId) maxId = s.integId;
  }
  const targetDid = principalDid ?? tuple.issuerDid;
  if (
    targetDid !== undefined &&
    targetDid.length > 0 &&
    tuple.header.derivedIntegId !== EMPTY_INTEG_ID &&
    !principalByIntegId.has(tuple.header.derivedIntegId)
  ) {
    principalByIntegId.set(tuple.header.derivedIntegId, targetDid);
  }
  return maxId;
}

/**
 * Re-populates `integTable` up through `maxIntegId` when reopening a durable
 * SQLite tuple store from disk so every persisted `IntegRecordId` resolves to
 * its `authored-by` principal claim.
 */
export function hydratePersistedIntegTable(
  integTable: IntegRecordTable,
  maxIntegId: IntegRecordId,
  principalByIntegId: ReadonlyMap<IntegRecordId, string>,
): void {
  while (integTable.recordCount <= maxIntegId) {
    const nextId = integTable.recordCount;
    const principal = principalByIntegId.get(nextId);
    if (principal !== undefined) {
      integTable.internRecord({ valueBound: [authoredByAtom(principal)] });
    }
    if (integTable.recordCount === nextId) {
      integTable.internRecord({
        valueBound: [authoredByAtom(`did:key:hydrated-integ-${nextId}`)],
      });
    }
  }
}
