/**
 * Canonical signed Mode A records. Binary lengths and domain tags give router
 * challenges, receipt evidence and client statements one interpretation.
 */

import { sha256 } from "@commonfabric/content-hash";
import { decodeHex, encodeHex } from "@std/encoding/hex";
import {
  BOUND_SIGNATURE_LENGTH,
  ED25519_SIGNATURE_LENGTH,
  isMldsa65Did,
  isPrincipalDID,
  MLDSA65_PRINCIPAL_SIGNATURE_LENGTH,
  VerifierIdentity,
} from "@commonfabric/identity";
import {
  fromBase64url,
  toUnpaddedBase64url,
} from "@commonfabric/bytes/base64url";

import type { Signer } from "../interface.ts";

/**
 * The longest lease a routed statement may carry, from its signed issue time
 * and from the link agent's attested receipt. A compromised router that holds
 * a disconnected client's context open keeps the client's authority at most
 * this long after its last signature.
 */
export const MAX_ROUTED_LEASE_SECONDS = 600;
/** The longest a router challenge may stay open for a client's signature. */
export const ROUTED_CHALLENGE_SECONDS = 60;
/** How far a statement's issue time may run ahead of its attested receipt. */
export const ROUTED_CLOCK_SKEW_SECONDS = 120;
/**
 * How long after its link or context closes a proof bound to it can still be
 * unexpired: the longest lease, signed at the end of a challenge's life by a
 * clock running ahead by the most skew allowed.
 */
export const ROUTED_PROOF_HORIZON_SECONDS = MAX_ROUTED_LEASE_SECONDS +
  ROUTED_CHALLENGE_SECONDS + ROUTED_CLOCK_SKEW_SECONDS;

/**
 * The most bytes a routed control frame, and any record or field within it,
 * may hold: enough for a forwarded proof of three signed records.
 */
export const MAX_ROUTED_FRAME_BYTES = 32 * 1024;

/** The most bytes a signed routed record may hold, its signature included. */
export const MAX_SIGNED_ROUTED_RECORD_BYTES = 8192;

/**
 * The most bytes a record signed with a bare Ed25519 signature may hold. A
 * longer record from an Ed25519 signer ends in the bound form instead.
 */
const MAX_ED25519_SIGNED_RECORD_BYTES = 4096;

/** The most bytes a client statement may hold before its signature. */
const MAX_STATEMENT_PAYLOAD_BYTES = 1024;

/**
 * The length of the principal signature that ends a record `signer` signed,
 * `recordLength` bytes long (`docs/specs/hybrid-identity.md`, "Routed memory
 * records"): an ML-DSA-65 key's, or for an Ed25519 signer the bound form when
 * the record is longer than a bare-signed record can be.
 */
export function routedSignatureLength(
  signer: string,
  recordLength: number,
): number {
  if (isMldsa65Did(signer)) return MLDSA65_PRINCIPAL_SIGNATURE_LENGTH;
  return recordLength > MAX_ED25519_SIGNED_RECORD_BYTES
    ? BOUND_SIGNATURE_LENGTH
    : ED25519_SIGNATURE_LENGTH;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

/** Refuses a malformed routed record without exposing its content. */
export function requireRouted(condition: unknown): asserts condition {
  if (!condition) throw new Error("Routed memory request denied");
}

/** Writer for bounded, big-endian router records. */
export class RoutedWriter {
  #parts: Uint8Array[];

  /** Starts a record with its four-byte domain tag. */
  constructor(tag: string) {
    requireRouted(tag.length === 4);
    this.#parts = [encoder.encode(tag)];
  }

  /** The concatenated canonical record. */
  get bytes(): Uint8Array {
    const result = new Uint8Array(
      this.#parts.reduce((size, part) => size + part.length, 0),
    );
    let offset = 0;
    for (const part of this.#parts) {
      result.set(part, offset);
      offset += part.length;
    }
    requireRouted(result.length <= MAX_ROUTED_FRAME_BYTES);
    return result;
  }

  /** Appends a fixed-size field. */
  fixed(bytes: Uint8Array): this {
    this.#parts.push(bytes.slice());
    return this;
  }

  /** Appends a two-byte-length-prefixed field. */
  blob(bytes: Uint8Array): this {
    requireRouted(bytes.length <= MAX_ROUTED_FRAME_BYTES);
    return this.fixed(new Uint8Array([bytes.length >> 8, bytes.length & 255]))
      .fixed(bytes);
  }

  /** Appends a bounded ASCII string. */
  text(value: string): this {
    requireRouted(
      value.length > 0 && value.length <= 256 && /^[\x21-\x7e]+$/.test(value),
    );
    return this.blob(encoder.encode(value));
  }

  /** Appends an integral Unix second or control sequence. */
  time(value: number): this {
    requireRouted(Number.isSafeInteger(value) && value >= 0);
    const bytes = new Uint8Array(8);
    new DataView(bytes.buffer).setBigUint64(0, BigInt(value));
    return this.fixed(bytes);
  }

  /**
   * Signs the exact record bytes with their domain tag. A record signed with
   * a bare Ed25519 signature must stay short enough for a verifier to read
   * that signature's length from the record's.
   */
  async sign(identity: Signer): Promise<Uint8Array> {
    const payload = this.bytes;
    const signature = await identity.sign(payload);
    if (signature.error) throw signature.error;
    const signed = this.fixed(signature.ok).bytes;
    requireRouted(
      signed.length <= MAX_SIGNED_ROUTED_RECORD_BYTES &&
        signed.length - payload.length ===
          routedSignatureLength(identity.did(), signed.length),
    );
    return signed;
  }
}

/** Reader that refuses truncated fields and trailing record bytes. */
export class RoutedReader {
  #bytes: Uint8Array;
  #offset = 4;

  /** Checks a record's size and domain tag. */
  constructor(bytes: Uint8Array, tag: string) {
    requireRouted(bytes.length >= 4 && bytes.length <= MAX_ROUTED_FRAME_BYTES);
    requireRouted(decoder.decode(bytes.subarray(0, 4)) === tag);
    this.#bytes = bytes;
  }

  /** Reads exactly `length` bytes. */
  fixed(length: number): Uint8Array {
    requireRouted(length >= 0 && this.#offset + length <= this.#bytes.length);
    const result = this.#bytes.slice(this.#offset, this.#offset + length);
    this.#offset += length;
    return result;
  }

  /** Reads a length-prefixed field. */
  blob(): Uint8Array {
    const length = this.fixed(2);
    return this.fixed(length[0] * 256 + length[1]);
  }

  /** Reads a bounded ASCII string. */
  text(): string {
    const value = decoder.decode(this.blob());
    requireRouted(
      value.length > 0 && value.length <= 256 && /^[\x21-\x7e]+$/.test(value),
    );
    return value;
  }

  /** Reads a nonnegative safe integer. */
  time(): number {
    const bytes = this.fixed(8);
    const value = Number(new DataView(bytes.buffer).getBigUint64(0));
    requireRouted(Number.isSafeInteger(value));
    return value;
  }

  /** Refuses unconsumed bytes. */
  end(): void {
    requireRouted(this.#offset === this.#bytes.length);
  }
}

/** Verifies a signature over an exact domain-separated record. */
export async function verifyRoutedRecord(
  bytes: Uint8Array,
  did: string,
): Promise<Uint8Array> {
  requireRouted(
    bytes.length <= MAX_SIGNED_ROUTED_RECORD_BYTES && isPrincipalDID(did),
  );
  const payload = routedRecordPayload(bytes, did);
  const identity = await VerifierIdentity.fromDid(did);
  const verified = await identity.verify({
    payload,
    signature: bytes.slice(payload.length),
  });
  if (verified.error) throw verified.error;
  return payload;
}

/**
 * The payload of a record `did` signed: the record less the signature its
 * length and signer imply. Refuses a record too short to hold its tag and
 * that signature.
 */
export function routedRecordPayload(
  bytes: Uint8Array,
  did: string,
): Uint8Array {
  const length = routedSignatureLength(did, bytes.length);
  requireRouted(bytes.length >= 4 + length);
  return bytes.slice(0, -length);
}

/** A routed connection-auth invocation decoded after client verification. */
export interface RoutedStatement {
  principal: string;
  router: string;
  deployment: string;
  challenge: Uint8Array;
  iat: number;
  exp: number;
}

/** Builds the client-signed routed invocation payload. */
export function routedStatementPayload(
  statement: RoutedStatement,
): RoutedWriter {
  requireRouted(
    isPrincipalDID(statement.principal) &&
      isPrincipalDID(statement.router) &&
      statement.challenge.length === 32,
  );
  return new RoutedWriter("mra1").text(statement.principal)
    .text("connection.auth").text(statement.router).text("memory")
    .text(statement.deployment).fixed(statement.challenge)
    .time(statement.iat).time(statement.exp);
}

/** Decodes and verifies the client's signature before returning any fields. */
export async function readRoutedStatement(
  bytes: Uint8Array,
): Promise<RoutedStatement> {
  requireRouted(bytes.length <= MAX_SIGNED_ROUTED_RECORD_BYTES);
  const principal = new RoutedReader(bytes, "mra1").text();
  const payload = routedRecordPayload(bytes, principal);
  requireRouted(payload.length <= MAX_STATEMENT_PAYLOAD_BYTES);
  const reader = new RoutedReader(payload, "mra1");
  requireRouted(reader.text() === principal);
  requireRouted(reader.text() === "connection.auth");
  const router = reader.text();
  requireRouted(reader.text() === "memory");
  const statement = {
    principal,
    router,
    deployment: reader.text(),
    challenge: reader.fixed(32),
    iat: reader.time(),
    exp: reader.time(),
  };
  reader.end();
  requireRouted(isPrincipalDID(router));
  await verifyRoutedRecord(bytes, principal);
  return statement;
}

/** Exact signed statement with the link agent's two signed evidence records. */
export interface RoutedProof {
  statement: Uint8Array;
  challenge: Uint8Array;
  receipt: Uint8Array;
}

/** Decodes the bounded forwarded-proof control payload. */
export function readRoutedProof(bytes: Uint8Array): RoutedProof {
  const r = new RoutedReader(bytes, "mrp1");
  const proof = { statement: r.blob(), challenge: r.blob(), receipt: r.blob() };
  r.end();
  return proof;
}

/** Holds forwarded evidence to the authenticated link and ticketed context. */
export async function verifyRoutedProof(proof: RoutedProof, options: {
  router: string;
  deployment: string;
  epoch: Uint8Array;
  context: Uint8Array;
  now: number;
}): Promise<RoutedStatement> {
  // Hash before decoding: receipt admission is about these exact statement bytes.
  const statementHash = sha256(proof.statement);
  const c = new RoutedReader(
    await verifyRoutedRecord(proof.challenge, options.router),
    "mrc1",
  );
  requireRouted(c.text() === options.deployment && c.text() === options.router);
  requireRouted(
    equalRoutedBytes(c.fixed(16), options.epoch) &&
      equalRoutedBytes(c.fixed(16), options.context),
  );
  const challenge = c.fixed(32);
  const issued = c.time();
  const expires = c.time();
  c.end();
  const r = new RoutedReader(
    await verifyRoutedRecord(proof.receipt, options.router),
    "mrr1",
  );
  requireRouted(equalRoutedBytes(r.fixed(32), sha256(proof.challenge)));
  const principal = r.text();
  requireRouted(equalRoutedBytes(r.fixed(32), statementHash));
  const received = r.time();
  r.end();
  requireRouted(
    expires > issued && expires - issued <= ROUTED_CHALLENGE_SECONDS &&
      issued <= received &&
      received < expires && received <= options.now,
  );
  const s = await readRoutedStatement(proof.statement);
  requireRouted(
    s.principal === principal && s.router === options.router &&
      s.deployment === options.deployment &&
      equalRoutedBytes(s.challenge, challenge),
  );
  requireRouted(
    s.iat <= received + ROUTED_CLOCK_SKEW_SECONDS && s.exp > s.iat &&
      s.exp > options.now &&
      s.exp <= s.iat + MAX_ROUTED_LEASE_SECONDS &&
      s.exp <= received + MAX_ROUTED_LEASE_SECONDS,
  );
  return s;
}

/** Compares bounded public control fields. */
export function equalRoutedBytes(left: Uint8Array, right: Uint8Array): boolean {
  return left.length === right.length &&
    left.every((byte, i) => byte === right[i]);
}

/** Canonical, unpadded base64url for statement transport. */
export function routedBase64(bytes: Uint8Array): string {
  return toUnpaddedBase64url(bytes);
}

/** Decodes a canonical, bounded statement transport string. */
export function readRoutedBase64(value: unknown): Uint8Array {
  requireRouted(
    typeof value === "string" &&
      value.length <= Math.ceil(MAX_SIGNED_ROUTED_RECORD_BYTES * 4 / 3) &&
      /^[A-Za-z0-9_-]+$/.test(value),
  );
  let bytes: Uint8Array | undefined;
  try {
    bytes = fromBase64url(value);
  } catch {
    // Text no encoder writes, such as a lone final character or nonzero bits
    // past the last whole byte, is refused below like any other.
  }
  requireRouted(
    bytes !== undefined && routedBase64(bytes) === value &&
      bytes.length <= MAX_SIGNED_ROUTED_RECORD_BYTES,
  );
  return bytes;
}

/** Canonical lowercase hex for context, epoch, ticket and challenge identifiers. */
export function routedHex(bytes: Uint8Array): string {
  return encodeHex(bytes);
}

/** Reads one fixed-size lowercase hex identifier. */
export function readRoutedHex(value: unknown, size: number): Uint8Array {
  requireRouted(
    typeof value === "string" && value.length === size * 2 &&
      /^[0-9a-f]+$/.test(value),
  );
  return decodeHex(value);
}
