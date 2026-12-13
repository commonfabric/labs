/** Encodes signed genesis and template-free review on a deployment socket. */

import { sha256 } from "@commonfabric/content-hash";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
} from "./binary.ts";
import { queryFields, readQueryFields } from "./codec.ts";
import { writeHash } from "./source.ts";

/** Signed facts in SPACE-2. Keys are DID digests in lowercase hex. */
export type Genesis = {
  readonly space: string;
  readonly firstOwner: string;
  readonly root?: string;
  readonly createdAtMs: bigint;
  readonly signature: string;
};

/** Permanent handler identifiers for actions that require a gesture. */
export type ReviewedVerb = 1 | 2 | 4 | 5 | 6;

/** A space creation or nonce request carries no session authority of its own. */
export type SpaceRequest =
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
  };

/** Replies share the delivery sequence of all spaces on the socket. */
export type SpaceReply =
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
  };

const kinds = { create: 26, created: 27, review: 28, nonce: 29 };
const proofLength = 5261;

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

/** Covers exactly the genesis facts, including the presence of a root. */
export function genesisSigningBytes(g: Omit<Genesis, "signature">): Bytes {
  return field((w) => {
    w.bytes(new TextEncoder().encode("cf-space-genesis/v1\0"));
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
  surface: "shell" | "terminal";
}): Bytes {
  if (review.surface !== "shell" && review.surface !== "terminal") {
    throw new TypeError("Invalid review surface");
  }
  return field((w) => {
    w.bytes(new TextEncoder().encode("cf-space-review/v1\0"));
    writeHash(w, review.space);
    w.u32(verb(review.verbId));
    w.bytes(new Uint8Array(sha256(review.arguments)));
    writeHash(w, review.nonce);
    w.u64(review.gestureTimeMs);
    w.u8(review.surface === "shell" ? 1 : 2);
  });
}

/** Carries all signed bytes in the event evidence before the session proof. */
export function spaceReviewEvidence(signed: Bytes, proof: Bytes): Bytes {
  if (proof.length !== proofLength) throw new TypeError("Invalid proof");
  return field((w) => {
    w.bytes(signed);
    w.bytes(proof);
  });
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
      if (
        g.signature.length !== proofLength * 2 ||
        !/^[0-9a-f]+$/.test(g.signature)
      ) {
        throw new TypeError("Invalid genesis signature");
      }
      return queryFields(w, m.requestId, [
        hash(g.space),
        hash(g.firstOwner),
        g.root === undefined ? new Uint8Array() : hash(g.root),
        field((v) => v.u64(g.createdAtMs)),
        Uint8Array.fromHex(g.signature),
      ]);
    }
    case "created": {
      const result = m.result;
      return queryFields(w, m.requestId, [field((v) => {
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
      return queryFields(w, m.requestId, [
        hash(m.space),
        field((v) => v.u32(verb(m.verbId))),
      ]);
    case "nonce":
      return queryFields(w, m.requestId, [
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
  const { requestId, fields } = readQueryFields(
    r,
    kind === kinds.create ? 6 : kind === kinds.created ? 2 : 3,
  );
  const fixed = (tag: number, width = 32) => {
    const v = fields.get(tag)!;
    if (v.length !== width) throw new TypeError("Invalid space field");
    return v;
  };
  const time = (tag: number) => new FrameReader(fixed(tag, 8), "payload").u64();
  if (kind === kinds.create) {
    return {
      kind: "create",
      requestId,
      genesis: {
        space: fixed(2).toHex(),
        firstOwner: fixed(3).toHex(),
        ...(fields.get(4)!.length ? { root: fixed(4).toHex() } : {}),
        createdAtMs: time(5),
        signature: fixed(6, proofLength).toHex(),
      },
    };
  }
  if (kind === kinds.review) {
    return {
      kind: "review",
      requestId,
      space: fixed(2).toHex(),
      verbId: verb(new FrameReader(fixed(3, 4), "payload").u32()),
    };
  }
  if (seq === undefined) throw new TypeError("Unknown space message");
  if (kind === kinds.nonce) {
    return {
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
  return { kind: "created", seq, requestId, result };
}
