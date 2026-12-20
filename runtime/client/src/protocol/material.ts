/** Exchanges FOLLOW-41 material over an authenticated server connection. */

import { sha256 } from "@commonfabric/content-hash";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
} from "./binary.ts";
import { queryFields } from "./codec.ts";
import { writeHash } from "./source.ts";

const request = 31, response = 32;

/** Correlation within one server connection and source generation. */
interface Correlation {
  /** Nonzero identifier assigned by the reading server. */
  readonly requestId: number;

  /** Source generation observed by the reader. */
  readonly generation: bigint;
}

/** Identifies one published plan, lock or bundle by digest. */
export interface MaterialRequest extends Correlation {
  /** Request discriminator. */
  readonly kind: "materialRequest";

  /** Digest of the source space DID in lowercase hex. */
  readonly sourceSpace: string;

  /** Published lineage in lowercase hex. */
  readonly lineage: string;

  /** SHA-256 digest of the requested bytes in lowercase hex. */
  readonly hash: string;

  /** Signed viewer proof, empty for a public read. */
  readonly viewerProof: Bytes;
}

/** A uniform refusal has null material. An empty file has zero bytes. */
export interface MaterialResponse extends Correlation {
  /** Reply discriminator. */
  readonly kind: "materialResponse";

  /** Unverified until matched to a request by decodeMaterialResponse(). */
  readonly material: Bytes | null;
}

function digest(value: string) {
  const w = new FrameWriter("payload");
  writeHash(w, value);
  return w.finish();
}

/** Writes the required fields in canonical tag order. */
export function encodeMaterialMessage(m: MaterialRequest | MaterialResponse) {
  const w = new FrameWriter();
  const generation = new FrameWriter("payload");
  generation.u64(m.generation);
  w.messageKind(m.kind === "materialRequest" ? request : response);
  const fields = m.kind === "materialRequest"
    ? [digest(m.sourceSpace), digest(m.lineage), digest(m.hash), m.viewerProof]
    : [
      Uint8Array.of(Number(m.material !== null)),
      m.material ?? new Uint8Array(),
    ];
  return queryFields(w, { requestId: m.requestId }, [
    generation.finish(),
    ...fields,
  ]);
}

/** Checks framing and skips extensions, including client session tags. */
export function decodeMaterialMessage(
  bytes: Bytes,
): MaterialRequest | MaterialResponse {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== request && kind !== response) {
    throw new TypeError("Expected material exchange");
  }
  const r = new FrameReader(body, "payload");
  const count = kind === request ? 6 : 4;
  const fields = new Map<number, Bytes>();
  r.list(() => {
    const tag = r.u8(), field = r.blob();
    if (tag < 1 || tag > count) return;
    if (fields.has(tag)) throw new TypeError("Duplicate material field");
    fields.set(tag, field);
  });
  r.end();
  function field(tag: number, length?: number) {
    const b = fields.get(tag);
    if (!b || length !== undefined && b.length !== length) {
      throw new TypeError("Invalid material field");
    }
    return b;
  }
  const requestId = new FrameReader(field(1, 4), "payload").u32();
  if (!requestId) throw new TypeError("Missing material request ID");
  const generation = new FrameReader(field(2, 8), "payload").u64();
  if (kind === request) {
    return {
      kind: "materialRequest",
      requestId,
      generation,
      sourceSpace: field(3, 32).toHex(),
      lineage: field(4, 32).toHex(),
      hash: field(5, 32).toHex(),
      viewerProof: field(6),
    };
  }
  const ok = new FrameReader(field(3, 1), "payload").bool();
  const payload = field(4);
  if (!ok && payload.length) throw new TypeError("Invalid material refusal");
  return {
    kind: "materialResponse",
    requestId,
    generation,
    material: ok ? payload : null,
  };
}

/** Checks correlation and content before returning material to the reader. */
export function decodeMaterialResponse(
  bytes: Bytes,
  query: MaterialRequest,
): MaterialResponse {
  const reply = decodeMaterialMessage(bytes);
  if (
    reply.kind !== "materialResponse" || reply.requestId !== query.requestId ||
    reply.generation !== query.generation ||
    reply.material !== null && sha256(reply.material).toHex() !== query.hash
  ) {
    throw new TypeError("Mismatched material response");
  }
  return reply;
}
