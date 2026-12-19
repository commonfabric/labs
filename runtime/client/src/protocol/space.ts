/** Encodes signed genesis and review on a deployment socket. */

import { sha256 } from "@commonfabric/content-hash";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
  type Session,
} from "./binary.ts";
import { queryFields, readQueryFields } from "./codec.ts";
import { coseRecord, readCoseSign1 } from "./cose.ts";
import { readValue, type ResultValue, writeValue } from "./outcome.ts";
import { writeHash } from "./source.ts";

/** Signed facts in SPACE-2. Keys are DID digests in lowercase hex. */
export type Genesis = {
  readonly space: string;
  readonly firstOwner: string;
  readonly root?: string;
  readonly createdAtMs: bigint;

  /**
   * The space's public key, which `space` is the digest of, in lowercase hex.
   * The signature does not cover it.
   */
  readonly spaceKey: string;

  /**
   * A `COSE_Sign1` that `coseSign1()` wrote, whose signature that key made,
   * in lowercase hex. Its payload is detached: it is what
   * `genesisSigningBytes()` returns.
   */
  readonly signature: string;
};

/** Permanent handler identifiers for actions that require a gesture. */
export type ReviewedVerb = 1 | 2 | 4 | 5 | 6;

/** A space creation or nonce request carries no session authority of its own. */
export type SpaceRequest =
  & Session
  & (
    | {
      readonly kind: "create";
      readonly requestId: number;
      readonly genesis: Genesis;
    }
    | {
      readonly kind: "review";
      readonly requestId: number;
      readonly space: string;
      readonly verbId: ReviewedVerb;
      readonly genesis?: Genesis;
    }
    | {
      readonly kind: "review";
      readonly requestId: number;
      readonly space: string;
      readonly instance: string;
      readonly verbId: number;
      readonly action?: {
        readonly owningRow: string;
        readonly templateHash: string;
        readonly actionNode: number;
        readonly positions: { readonly space: bigint; readonly user?: bigint };
      };
    }
  );

/** Replies share the delivery sequence of all spaces in the session. */
export type SpaceReply =
  & Session
  & (
    | {
      readonly kind: "created";
      readonly seq: bigint;
      readonly requestId: number;
      readonly result:
        | {
          readonly kind: "created";
          readonly space: string;
          readonly generation: bigint;
          readonly spaceInstance: string;
        }
        | { readonly kind: "refused" }
        | { readonly kind: "busy"; readonly retryAfterMs: number };
    }
    | {
      readonly kind: "nonce";
      readonly seq: bigint;
      readonly requestId: number;
      readonly nonce: string;
      readonly expiresAtMs: bigint;
    }
  );

const kinds = { create: 26, created: 27, review: 28, nonce: 29 };
const keyLength = 1952;
const signatureLength = 3309;
// Evidence holds at least a signature and the key that made it.
const proofLength = signatureLength + keyLength;

function field(write: (w: FrameWriter) => void): Bytes {
  const w = new FrameWriter("payload");
  write(w);
  return w.finish();
}

function hash(key: string) {
  return field((w) => writeHash(w, key));
}

function verb(id: number): ReviewedVerb {
  if (id === 1 || id === 2 || id === 4 || id === 5 || id === 6) return id;
  throw new TypeError("Expected a reviewed verb");
}

/**
 * Returns `bytes` where they are the `COSE_Sign1` of a genesis.
 *
 * @throws {TypeError} For any other bytes.
 */
function genesisSignature(bytes: Bytes) {
  try {
    readCoseSign1(bytes);
  } catch {
    throw new TypeError("Invalid genesis signature");
  }
  return bytes;
}

/** Covers exactly the genesis facts, including the presence of a root. */
export function genesisSigningBytes(
  g: Omit<Genesis, "signature" | "spaceKey">,
): Bytes {
  return field((w) => {
    w.bytes(new TextEncoder().encode("cf-space-genesis/v2\0"));
    writeHash(w, g.space);
    writeHash(w, g.firstOwner);
    w.bool(g.root !== undefined);
    if (g.root !== undefined) writeHash(w, g.root);
    w.u64(g.createdAtMs);
  });
}

/** Signs the exact ABI argument record shown on the trusted surface. */
export function spaceReviewSigningBytes(review: {
  space: string;
  verbId: ReviewedVerb;
  arguments: Bytes;
  nonce: string;
  gestureTimeMs: bigint;
  surface: "shell" | "terminal" | "native";
}): Bytes {
  return field((w) => {
    w.bytes(new TextEncoder().encode("cf-space-review/v2\0"));
    writeHash(w, review.space);
    w.u32(verb(review.verbId));
    w.bytes(
      new Uint8Array(
        sha256(
          review.verbId === 5
            ? inviteReview(review.arguments)
            : review.arguments,
        ),
      ),
    );
    writeHash(w, review.nonce);
    w.u64(review.gestureTimeMs);
    switch (review.surface) {
      case "shell":
        return w.u8(1);
      case "terminal":
        return w.u8(2);
      case "native":
        return w.u8(3);
      default:
        throw new TypeError("Invalid review surface");
    }
  });
}

/**
 * Writes the event evidence: a `COSE_Sign1` that carries all signed bytes,
 * and then the session key's public key.
 *
 * @throws {TypeError} If `signature` or `key` has the wrong length.
 */
export function spaceReviewEvidence(
  signed: Bytes,
  signature: Bytes,
  key: Bytes,
): Bytes {
  if (signature.length !== signatureLength) {
    throw new TypeError("Invalid signature");
  }
  if (key.length !== keyLength) throw new TypeError("Invalid key");
  return coseRecord(signed, signature, key);
}

/** Writes required tags in ascending order. */
export function encodeSpaceMessage(m: SpaceRequest | SpaceReply): Bytes {
  const w = new FrameWriter();
  w.messageKind(kinds[m.kind]);
  if ("seq" in m) {
    if (m.seq === 0n) throw new TypeError("Invalid delivery sequence");
    w.u64(m.seq);
  }
  switch (m.kind) {
    case "create": {
      const g = m.genesis;
      if (!/^[0-9a-f]*$/.test(g.signature)) {
        throw new TypeError("Invalid genesis signature");
      }
      const signature = Uint8Array.fromHex(g.signature);
      genesisSignature(signature);
      if (
        g.spaceKey.length !== keyLength * 2 || !/^[0-9a-f]+$/.test(g.spaceKey)
      ) {
        throw new TypeError("Invalid genesis key");
      }
      return queryFields(w, m, [
        hash(g.space),
        hash(g.firstOwner),
        g.root === undefined ? new Uint8Array() : hash(g.root),
        field((v) => v.u64(g.createdAtMs)),
        signature,
        Uint8Array.fromHex(g.spaceKey),
      ]);
    }
    case "created": {
      const result = m.result;
      return queryFields(w, m, [field((v) => {
        switch (result.kind) {
          case "created":
            v.u8(0);
            writeHash(v, result.space);
            v.u64(result.generation);
            writeHash(v, result.spaceInstance);
            break;
          case "refused":
            v.u8(1);
            break;
          case "busy":
            v.u8(2);
            v.u32(result.retryAfterMs);
            break;
        }
      })]);
    }
    case "review":
      if ("genesis" in m && m.genesis) {
        if (m.verbId !== 1 || m.genesis.space !== m.space) {
          throw new TypeError("Invalid creation review");
        }
        return queryFields(w, m, [
          hash(m.space),
          field((v) => v.u32(m.verbId)),
          encodeSpaceMessage({
            kind: "create",
            requestId: m.requestId,
            genesis: m.genesis,
          }),
        ]);
      }
      if ("instance" in m) {
        return queryFields(w, m, [
          hash(m.space),
          field((v) => v.u32(m.verbId)),
          field((v) => {
            writeHash(v, m.instance);
            if (m.action) {
              writeHash(v, m.action.owningRow);
              writeHash(v, m.action.templateHash);
              v.u32(m.action.actionNode);
              v.u64(m.action.positions.space);
              if (m.action.positions.user !== undefined) {
                v.u64(m.action.positions.user);
              }
            }
          }),
        ]);
      }
      return queryFields(w, m, [
        hash(m.space),
        field((v) => v.u32(verb(m.verbId))),
      ]);
    case "nonce":
      return queryFields(w, m, [
        hash(m.nonce),
        field((v) => v.u64(m.expiresAtMs)),
      ]);
  }
}

/** Checks field widths and ignores unknown extensions in any position. */
export function decodeSpaceMessage(bytes: Bytes): SpaceRequest | SpaceReply {
  const { kind, body } = readEnvelope(bytes);
  const r = new FrameReader(body, "payload");
  const seq = kind === kinds.created || kind === kinds.nonce
    ? r.u64()
    : undefined;
  if (seq === 0n) throw new TypeError("Invalid delivery sequence");
  const { requestId, fields, route } = readQueryFields(
    r,
    kind === kinds.create ? 7 : kind === kinds.created ? 2 : 3,
    kind === kinds.review ? 4 : undefined,
  );
  const fixed = (tag: number, width = 32) => {
    const v = fields.get(tag)!;
    if (v.length !== width) throw new TypeError("Invalid space field");
    return v;
  };
  const time = (tag: number) => new FrameReader(fixed(tag, 8), "payload").u64();
  if (kind === kinds.create) {
    return {
      ...route,
      kind: "create",
      requestId,
      genesis: {
        space: fixed(2).toHex(),
        firstOwner: fixed(3).toHex(),
        ...(fields.get(4)!.length ? { root: fixed(4).toHex() } : {}),
        createdAtMs: time(5),
        spaceKey: fixed(7, keyLength).toHex(),
        signature: genesisSignature(fields.get(6)!).toHex(),
      },
    };
  }
  if (kind === kinds.review) {
    if (fields.has(4)) {
      const target = fields.get(4)!;
      if (
        target.length > proofLength &&
        readEnvelope(target).kind === kinds.create
      ) {
        const nested = decodeSpaceMessage(target);
        if (
          nested.kind !== "create" || nested.requestId !== requestId ||
          nested.genesis.space !== fixed(2).toHex() ||
          new FrameReader(fixed(3, 4), "payload").u32() !== 1
        ) {
          throw new TypeError("Invalid creation review");
        }
        return {
          ...route,
          kind: "review",
          requestId,
          space: nested.genesis.space,
          verbId: 1,
          genesis: nested.genesis,
        };
      }
      if (![32, 108, 116].includes(target.length)) {
        throw new TypeError("Invalid review target");
      }
      const action = target.length === 32 ? undefined : {
        owningRow: target.subarray(32, 64).toHex(),
        templateHash: target.subarray(64, 96).toHex(),
        actionNode: new FrameReader(target.subarray(96), "payload").u32(),
        positions: {
          space: new FrameReader(target.subarray(100), "payload").u64(),
          ...(target.length === 116
            ? { user: new FrameReader(target.subarray(108), "payload").u64() }
            : {}),
        },
      };
      return {
        ...route,
        kind: "review",
        requestId,
        space: fixed(2).toHex(),
        verbId: new FrameReader(fixed(3, 4), "payload").u32(),
        instance: target.subarray(0, 32).toHex(),
        ...(action ? { action } : {}),
      };
    }
    return {
      ...route,
      kind: "review",
      requestId,
      space: fixed(2).toHex(),
      verbId: verb(new FrameReader(fixed(3, 4), "payload").u32()),
    };
  }
  if (seq === undefined) throw new TypeError("Unknown space message");
  if (kind === kinds.nonce) {
    return {
      ...route,
      kind: "nonce",
      seq,
      requestId,
      nonce: fixed(2).toHex(),
      expiresAtMs: time(3),
    };
  }
  const v = new FrameReader(fields.get(2)!, "payload");
  let result: Extract<SpaceReply, { kind: "created" }>["result"];
  switch (v.u8()) {
    case 0:
      result = {
        kind: "created",
        space: v.bytes(32).toHex(),
        generation: v.u64(),
        spaceInstance: v.bytes(32).toHex(),
      };
      break;
    case 1:
      result = { kind: "refused" };
      break;
    case 2:
      result = { kind: "busy", retryAfterMs: v.u32() };
      break;
    default:
      throw new TypeError("Invalid creation result");
  }
  v.end();
  return { ...route, kind: "created", seq, requestId, result };
}

/** Permanent identifiers used in reserved events and views. */
export const spaceVerbs = {
  grant: 1,
  revoke: 2,
  leave: 3,
  delete: 4,
  invite: 5,
  recover: 6,
  withdraw: 7,
  redeem: 8,
  instantiate: 9,
  bind: 10,
  remove: 11,
  forget: 12,
  branch: 13,
  merge: 14,
  discard: 15,
  undo: 16,
} as const;

/** Encodes a reserved event with the field IDs returned by describe. */
export function spaceArguments(
  fields: ReadonlyMap<number, ResultValue>,
): Bytes {
  return field((w) =>
    w.list([...fields].sort(([a], [b]) => a - b), ([id, v]) => {
      w.u32(id);
      writeValue(w, v);
    })
  );
}

/** Decodes a sorted reserved record before reconstructing a review. */
export function readSpaceArguments(bytes: Bytes): Map<number, ResultValue> {
  const r = new FrameReader(bytes, "payload");
  let previous = 0;
  const args = new Map(r.list(() => {
    const id = r.u32();
    if (id <= previous) throw new TypeError("Unsorted space arguments");
    previous = id;
    return [id, readValue(r)] as const;
  }));
  r.end();
  return args;
}

/** Encodes the full unsigned position or branch identifier. */
export function spacePosition(position: bigint): Bytes {
  return spaceArguments(
    new Map([[1, { kind: "bytes", value: field((w) => w.u64(position)) }]]),
  );
}

/** Encodes the redeem or withdraw event, including a secret only for redemption. */
export function invitationKey(id: Bytes, secret?: Bytes): Bytes {
  if (id.length !== 16) throw new TypeError("Invalid invitation ID");
  const fields = new Map<number, ResultValue>([[1, {
    kind: "bytes",
    value: id,
  }]]);
  if (secret) fields.set(2, { kind: "bytes", value: secret });
  return spaceArguments(fields);
}

/** Encodes the parameter vector for a one-shot invitation preview. */
export function invitationParameters(id: Bytes, secret?: Bytes): Bytes {
  if (id.length !== 16) throw new TypeError("Invalid invitation ID");
  return field((w) =>
    w.list(
      secret ? [id, secret] : [id],
      (value) => writeValue(w, { kind: "bytes", value }),
    )
  );
}

/** Trusted terms for an addressed or secret-bearing invitation. */
export interface Invitation {
  readonly id: Bytes;
  readonly role: 1 | 2;
  readonly addressee?: string;
  readonly secret?: Bytes;
  readonly uses: number;
  readonly expiresAtMs: bigint;
  readonly note: string;

  /** Space name claimed by the issuer. */
  readonly spaceName?: string;

  /** Inviter name claimed by the issuer. */
  readonly inviterName?: string;
}

/** Returns the event record. The signed review commits to a digest of its secret. */
export function inviteArguments(m: Invitation): Bytes {
  if (m.id.length !== 16) throw new TypeError("Invalid invitation ID");
  const fields = new Map<number, ResultValue>([
    [1, { kind: "bytes", value: m.id }],
    [2, { kind: "enum", value: m.role }],
    [4, { kind: "int", value: BigInt(m.uses) }],
    [5, { kind: "int", value: m.expiresAtMs }],
    [6, { kind: "bytes", value: new TextEncoder().encode(m.note) }],
  ]);
  if (m.addressee !== undefined) {
    fields.set(3, { kind: "bytes", value: hash(m.addressee) });
  }
  if (m.secret !== undefined) fields.set(7, { kind: "bytes", value: m.secret });
  for (const [id, name] of [[8, m.spaceName], [9, m.inviterName]] as const) {
    if (name === undefined) continue;
    if ([...name].length > 200 || !name.isWellFormed()) {
      throw new TypeError("Invalid invitation name");
    }
    fields.set(id, { kind: "bytes", value: new TextEncoder().encode(name) });
  }
  return spaceArguments(fields);
}

/** Reconstructs the exact SHARE-5 member-access warning and terms. */
function inviteReview(args: Bytes): Bytes {
  const fields = readSpaceArguments(args);
  const id = fields.get(1),
    role = fields.get(2),
    address = fields.get(3),
    uses = fields.get(4),
    expires = fields.get(5),
    note = fields.get(6),
    secret = fields.get(7),
    spaceName = fields.get(8),
    inviterName = fields.get(9);
  if (
    id?.kind !== "bytes" || id.value.length !== 16 || role?.kind !== "enum" ||
    (role.value !== 1 && role.value !== 2) ||
    (address && (address.kind !== "bytes" || address.value.length !== 32)) ||
    uses?.kind !== "int" || expires?.kind !== "int" || note?.kind !== "bytes" ||
    (secret && secret.kind !== "bytes") ||
    (spaceName && spaceName.kind !== "bytes") ||
    (inviterName && inviterName.kind !== "bytes") ||
    fields.size !== 5 + Number(!!address) + Number(!!secret) +
        Number(!!spaceName) + Number(!!inviterName)
  ) throw new TypeError("Invalid invitation");
  return field((w) => {
    const named = spaceName || inviterName;
    w.bytes(new TextEncoder().encode(
      named ? "cf-invite/member-access/names\0" : "cf-invite/member-access\0",
    ));
    w.bytes(id.value);
    w.u8(role.value);
    w.bool(!!address);
    if (address) w.bytes(address.value);
    w.u32(Number(uses.value));
    w.u64(expires.value);
    w.u64(BigInt(note.value.length));
    w.bytes(note.value);
    if (named) {
      for (const name of [spaceName, inviterName]) {
        w.bool(!!name);
        if (name) {
          w.u64(BigInt(name.value.length));
          w.bytes(name.value);
        }
      }
    }
    if (secret) w.bytes(new Uint8Array(sha256(secret.value)));
  });
}
