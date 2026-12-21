/** Canonical FOLLOW-8 publication envelopes and FOLLOW-29 server records. */

import { sha256 } from "@commonfabric/content-hash";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
} from "../protocol/binary.ts";
import {
  coseRecord,
  coseRecordLength,
  coseToBeSigned,
  readCoseRecord,
} from "../protocol/cose.ts";
import {
  decodeDelegation,
  decodeStoredDelegation,
  type Delegation,
  encodeDelegation,
  verifyChain,
} from "./delegation.ts";
import {
  parseDid,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  type SigningKey,
  verifyEarlierSignature,
  verifySignature,
} from "./principal.ts";

const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const domain = utf8.encode("cf-row/follow-v2\0");

/** The purpose of a statement in the earlier version of the format. */
const earlierDomain = utf8.encode("cf-row/follow\0");

/** Size of the key and the signature that end a record of that version. */
const earlierSuffixLength = PUBLIC_KEY_LENGTH + SIGNATURE_LENGTH;
const kinds = [
  "release",
  "retract",
  "deprecate",
  "hand-over",
  "upgrade",
] as const;

/** Permanent source and destination identifiers of one kind. */
type Pair = readonly [number, number];

/** Only the explicit pairs convey sink bindings and verb scope (FOLLOW-58). */
export interface ReplacementMap {
  /** Publisher of the target release. */
  publisher: string;

  /** Target release number. */
  number: bigint;

  /** Sink identifiers ordered by source. */
  sinks: readonly Pair[];

  /** Verb identifiers ordered by source. */
  verbs: readonly Pair[];
}

/** Destination of a deprecation, optionally carrying paired grants. */
export interface Replacement {
  /** Home of the replacement. */
  sourceSpace: string;

  /** Distinct target lineage. */
  lineage: Bytes;

  /** Omitted for an informational pointer. */
  map?: ReplacementMap;
}

/** The signed action at one position in the publication. */
export type ReleaseAction =
  | {
    /** New release. */
    kind: "release";

    /** Root executable digest. */
    plan: Bytes;

    /** Sub-pattern hashes in compile order. */
    subplans: readonly Bytes[];

    /** Compiler lock digest. */
    lock: Bytes;

    /** Bundle digest where source is offered. */
    bundle?: Bytes;

    /** Revision of the source lineage. */
    revision: bigint;

    /** Earliest release that can upgrade in one event. */
    base: bigint;

    /** Publisher metadata independent of source batch time. */
    issuedAtMs: bigint;
  }
  | {
    /** Withdrawal of one release. */
    kind: "retract";

    /** Number of the withdrawn release. */
    target: bigint;

    /** Publisher's explanation. */
    reason: string;

    /** Publisher's issue time. */
    issuedAtMs: bigint;
  }
  | {
    /** Advisory that leaves the publication open. */
    kind: "deprecate";

    /** Message for following owners. */
    note: string;

    /** Optional destination and map. */
    replacement?: Replacement;
  }
  | {
    /** Change of publisher after this statement. */
    kind: "hand-over";

    /** Principal expected for the next statement. */
    successor: string;
  };

/** Number and lineage to which the signature applies. */
interface Head {
  /** Permanent lineage identifier. */
  lineage: Bytes;

  /** Latest release number, repeated by control statements. */
  number: bigint;
}

/** Publisher and chain bound to the source of a release or control. */
export interface PublicationStatement extends Head {
  /** Principal represented by the session key. */
  publisher: string;

  /** Originating space. */
  sourceSpace: string;

  /** SHA-256 of the preceding signed statement. */
  previous?: Bytes;

  /** Session links in issuer order. */
  chain: readonly Delegation[];

  /** Change applied at this position. */
  action: ReleaseAction;
}

/** A server's signed account of a follow upgrade. */
export interface UpgradeRecord extends Head {
  /** Server signing directly. */
  server: string;

  /** Following space. */
  space: string;

  /** Identifier of the admitted follow. */
  followId: Bytes;

  /** Owner that recorded it. */
  owner: string;

  /** Followed publisher. */
  publisher: string;

  /** Digest of the installed release statement. */
  releaseDigest: Bytes;

  /** Plan replaced. */
  priorPlan: Bytes;

  /** Plan installed. */
  newPlan: Bytes;

  /** Core's reach summary. */
  reach: Bytes;

  /** Core's difference in reach. */
  difference: Bytes;

  /** Space log position. */
  position: bigint;
}

/** Publication or server statement before signing. */
export type Statement = PublicationStatement | UpgradeRecord;

/** Statement, its signature, and the key that made the signature. */
export interface SignedStatement {
  /** Fields covered by the signature. */
  statement: Statement;

  /** The signer's ML-DSA-65 public key. The signature does not cover it. */
  key: Bytes;

  /** The ML-DSA-65 signature alone. */
  signature: Bytes;

  /**
   * Present on a record of the earlier version of the format, which a server
   * serves from its store: the statement under the earlier purpose, then the
   * key, then a signature made in the context of the signer's identifier. No
   * client submits one.
   */
  earlier?: true;
}

function check(valid: boolean): asserts valid {
  if (!valid) throw new TypeError("Invalid release statement");
}

/** Rejects extra fields so no grant lies outside the signed bytes. */
function fields(value: object, names: string[]) {
  check(Object.keys(value).every((k) => names.includes(k)));
}

function equal(a: Uint8Array, b: Uint8Array) {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

/** Writes a finite map in strictly increasing source order. */
function writePairs(w: FrameWriter, pairs: readonly Pair[]) {
  let last = -1;
  w.list(pairs, (pair) => {
    check(pair.length === 2 && pair[0] > last);
    w.u32(last = pair[0]);
    w.u32(pair[1]);
  });
}

function text(value: string) {
  check(value.isWellFormed());
  return utf8.encode(value);
}

/**
 * Returns the exact payload to sign, rejecting noncanonical fields. With
 * `earlier`, returns the statement of a record of the earlier version, which
 * differs in its purpose.
 */
export function statementBytes(s: Statement, earlier = false) {
  const w = new FrameWriter("payload");
  const did = (v: string) => {
    check(!!parseDid(v));
    w.bytes(utf8.encode(v));
  };
  const hash = (v: Bytes) => {
    check(v.length === 32);
    w.bytes(v);
  };
  const optional = (v?: Bytes) => {
    w.bool(v !== undefined);
    if (v !== undefined) hash(v);
  };
  w.bytes(earlier ? earlierDomain : domain);
  w.u8(kinds.indexOf("action" in s ? s.action.kind : "upgrade"));
  did("action" in s ? s.publisher : s.server);
  did("action" in s ? s.sourceSpace : s.space);
  hash(s.lineage);
  w.u64(s.number);
  if ("action" in s) {
    fields(s, [
      "publisher",
      "sourceSpace",
      "lineage",
      "number",
      "previous",
      "chain",
      "action",
    ]);
    optional(s.previous);
    check(s.chain.length <= 4);
    w.list(s.chain, (l) => {
      check(l.kind !== "reads-for");
      w.blob(encodeDelegation(l));
    });
    const a = s.action;
    switch (a.kind) {
      case "release":
        fields(a, [
          "kind",
          "plan",
          "subplans",
          "lock",
          "bundle",
          "revision",
          "base",
          "issuedAtMs",
        ]);
        hash(a.plan);
        w.list(a.subplans, hash);
        hash(a.lock);
        optional(a.bundle);
        w.u64(a.revision);
        w.u64(a.base);
        w.u64(a.issuedAtMs);
        break;
      case "retract":
        fields(a, ["kind", "target", "reason", "issuedAtMs"]);
        w.u64(a.target);
        w.blob(text(a.reason));
        w.u64(a.issuedAtMs);
        break;
      case "deprecate": {
        fields(a, ["kind", "note", "replacement"]);
        w.blob(text(a.note));
        const r = a.replacement;
        w.u8(r === undefined ? 0 : r.map === undefined ? 1 : 2);
        if (r) {
          fields(r, ["sourceSpace", "lineage", "map"]);
          did(r.sourceSpace);
          hash(r.lineage);
          if (r.map) {
            fields(r.map, ["publisher", "number", "sinks", "verbs"]);
            did(r.map.publisher);
            w.u64(r.map.number);
            writePairs(w, r.map.sinks);
            writePairs(w, r.map.verbs);
          }
        }
        break;
      }
      case "hand-over":
        fields(a, ["kind", "successor"]);
        did(a.successor);
        break;
      default:
        throw new TypeError("Unknown publication action");
    }
  } else {
    fields(s, [
      "server",
      "space",
      "lineage",
      "number",
      "followId",
      "owner",
      "publisher",
      "releaseDigest",
      "priorPlan",
      "newPlan",
      "reach",
      "difference",
      "position",
    ]);
    hash(s.followId);
    did(s.owner);
    did(s.publisher);
    hash(s.releaseDigest);
    hash(s.priorPlan);
    hash(s.newPlan);
    w.blob(s.reach);
    w.blob(s.difference);
    w.u64(s.position);
  }
  const bytes = w.finish();
  check(
    (earlier
      ? bytes.length + earlierSuffixLength
      : coseRecordLength(bytes.length)) <= MAX_FRAME_BYTES,
  );
  return bytes;
}

/** Signs with a session key for a publication or directly with a server key. */
export function signStatement(
  statement: Statement,
  key: SigningKey,
): SignedStatement {
  return {
    statement,
    key: key.publicKey,
    signature: key.sign(coseToBeSigned(statementBytes(statement))),
  };
}

/**
 * Writes the `COSE_Sign1` that carries the canonical payload, and then the
 * signer's key. A record of the earlier version is written as it was read.
 */
export function encodeStatement(s: SignedStatement) {
  check(
    s.signature.length === SIGNATURE_LENGTH &&
      s.key.length === PUBLIC_KEY_LENGTH,
  );
  if (s.earlier) {
    return Uint8Array.of(
      ...statementBytes(s.statement, true),
      ...s.key,
      ...s.signature,
    );
  }
  return coseRecord(statementBytes(s.statement), s.signature, s.key);
}

/** Returns the parts of a record, which `encodeStatement()` wrote. */
function open(bytes: Bytes) {
  try {
    return readCoseRecord(bytes);
  } catch {
    throw new TypeError("Invalid release statement");
  }
}

/** Reads a publication body at its envelope's kind. */
function readAction(r: FrameReader, kind: typeof kinds[number]): ReleaseAction {
  switch (kind) {
    case "release":
      return {
        kind,
        plan: r.bytes(32),
        subplans: r.list(() => r.bytes(32)),
        lock: r.bytes(32),
        bundle: r.bool() ? r.bytes(32) : undefined,
        revision: r.u64(),
        base: r.u64(),
        issuedAtMs: r.u64(),
      };
    case "retract":
      return {
        kind,
        target: r.u64(),
        reason: decoder.decode(r.blob()),
        issuedAtMs: r.u64(),
      };
    case "deprecate": {
      const note = decoder.decode(r.blob());
      const mode = r.u8();
      check(mode <= 2);
      const pairs = () => r.list((): Pair => [r.u32(), r.u32()]);
      const replacement = mode === 0 ? undefined : {
        sourceSpace: decoder.decode(r.bytes(57)),
        lineage: r.bytes(32),
        map: mode === 2
          ? {
            publisher: decoder.decode(r.bytes(57)),
            number: r.u64(),
            sinks: pairs(),
            verbs: pairs(),
          }
          : undefined,
      };
      return { kind, note, replacement };
    }
    case "hand-over":
      return { kind, successor: decoder.decode(r.bytes(57)) };
    default:
      throw new TypeError("Unknown publication action");
  }
}

/**
 * Reads one canonical envelope in the current form, rejecting malformed and
 * trailing bytes.
 */
export function decodeStatement(bytes: Bytes): SignedStatement {
  return readStatement(bytes, false);
}

/**
 * Reads an envelope that a server serves from its store, in the current form
 * or in that of the earlier version.
 */
export function decodeStoredStatement(bytes: Bytes): SignedStatement {
  return readStatement(bytes, true);
}

function readStatement(bytes: Bytes, stored: boolean): SignedStatement {
  const earlier = stored &&
    earlierDomain.every((byte, index) => bytes[index] === byte);
  let parts;
  if (earlier) {
    const at = bytes.length - earlierSuffixLength;
    check(at >= earlierDomain.length);
    parts = {
      payload: bytes.slice(0, at),
      key: bytes.slice(at, at + PUBLIC_KEY_LENGTH),
      signature: bytes.slice(at + PUBLIC_KEY_LENGTH),
    };
  } else parts = open(bytes);
  const { payload, signature, key } = parts;
  const purpose = earlier ? earlierDomain : domain;
  const r = new FrameReader(payload, "payload");
  check(equal(r.bytes(purpose.length), purpose));
  const kind = kinds[r.u8()];
  const did = () => decoder.decode(r.bytes(57));
  const authority = did(),
    space = did(),
    lineage = r.bytes(32),
    number = r.u64();
  const statement: Statement = kind === "upgrade"
    ? {
      server: authority,
      space,
      lineage,
      number,
      followId: r.bytes(32),
      owner: did(),
      publisher: did(),
      releaseDigest: r.bytes(32),
      priorPlan: r.bytes(32),
      newPlan: r.bytes(32),
      reach: r.blob(),
      difference: r.blob(),
      position: r.u64(),
    }
    : {
      publisher: authority,
      sourceSpace: space,
      lineage,
      number,
      previous: r.bool() ? r.bytes(32) : undefined,
      chain: r.list(
        () => (stored ? decodeStoredDelegation : decodeDelegation)(r.blob()),
        4,
      ),
      action: readAction(r, kind),
    };
  const result: SignedStatement = {
    statement,
    signature,
    key,
    ...(earlier && { earlier: true as const }),
  };
  check(equal(encodeStatement(result), bytes));
  return result;
}

/** Hashes the complete envelope, including its signature and key. */
export function statementDigest(s: SignedStatement): Bytes {
  return sha256(encodeStatement(s)).slice();
}

/**
 * Checks the expected publisher and previously verified head, or the expected
 * server for an upgrade. Throws on a failed check. Historical links use the
 * source batch time. Revocation is checked at session admission.
 */
export function verifyStatement(
  signed: SignedStatement,
  previous: SignedStatement | undefined,
  expected: string,
  recordedAtMs: bigint,
) {
  const s = signed.statement;
  const payload = signed.earlier
    ? statementBytes(s, true)
    : coseToBeSigned(statementBytes(s));
  check(
    s.number > 0n && recordedAtMs >= 0n &&
      recordedAtMs <= 0xffff_ffff_ffff_ffffn,
  );
  let signer = expected;
  if ("action" in s) {
    check(s.publisher === expected);
    let last = 0n;
    if (previous) {
      const p = previous.statement;
      check(
        "action" in p && p.sourceSpace === s.sourceSpace &&
          equal(p.lineage, s.lineage) &&
          (p.action.kind === "hand-over" ? p.action.successor : p.publisher) ===
            expected &&
          s.previous !== undefined &&
          equal(s.previous, statementDigest(previous)),
      );
      last = p.number;
    } else check(s.previous === undefined);
    const a = s.action;
    if (a.kind === "release") check(s.number === last + 1n && a.base <= last);
    else {
      check(s.number === last);
      if (a.kind === "retract") check(a.target > 0n && a.target <= last);
      if (a.kind === "hand-over") check(a.successor !== expected);
      if (a.kind === "deprecate" && a.replacement) {
        check(
          !equal(a.replacement.lineage, s.lineage) &&
            a.replacement.map?.number !== 0n,
        );
      }
    }
    signer = s.chain.at(-1)?.delegate ?? expected;
    const authority = verifyChain(
      s.chain,
      signer,
      undefined,
      recordedAtMs,
      () => false,
    );
    check(!authority.actsFor && authority.issuer === expected);
  } else check(!previous && s.server === expected);
  check(
    signed.earlier
      ? verifyEarlierSignature(signer, signed.key, payload, signed.signature)
      : verifySignature(signed.key, payload, signed.signature) === signer,
  );
  return true;
}
