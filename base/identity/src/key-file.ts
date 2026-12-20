/**
 * Key files: the PEM text an identity's secrets are kept in on disk, in an
 * environment variable, or in a secret manager. `docs/specs/hybrid-identity.md`
 * ("Key files and stored keys") specifies them.
 *
 * - A `PRIVATE KEY` block is an Ed25519 PKCS#8 key, whose 32 private-key
 *   bytes are the seed of an Ed25519 principal.
 * - A `COMMONFABRIC ML-DSA-65 SEED` block is the 32-byte seed of an ML-DSA-65
 *   key: of an ML-DSA-65 principal when it stands alone, and of the ML-DSA-65
 *   key an Ed25519 principal binds when it follows that principal's PKCS#8
 *   block.
 */

import { decode, encode } from "@commonfabric/text/utf8";
import { base64pad } from "multiformats/bases/base64";

/** The PEM label of an Ed25519 PKCS#8 key. */
export const PKCS8_LABEL = "PRIVATE KEY";

/** The PEM label of an ML-DSA-65 principal's seed. */
export const MLDSA65_SEED_LABEL = "COMMONFABRIC ML-DSA-65 SEED";

/** The labels a key file may carry. */
export type KeyFileLabel = typeof PKCS8_LABEL | typeof MLDSA65_SEED_LABEL;

/** A block of either label in a text, capturing its label and body. */
const PEM_BLOCK = new RegExp(
  `-----BEGIN (${PKCS8_LABEL}|${MLDSA65_SEED_LABEL})-----` +
    `([\\s\\S]*?)-----END \\1-----`,
  "g",
);

/** Padded base64: groups of four characters, the last ending in `=` or `==`. */
const PADDED_BASE64 =
  /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

/**
 * Encodes `bytes` as a PEM block labelled `label`, as RFC 7468 describes it:
 * padded base64 in lines of 64 characters between the two marker lines.
 */
export function toPEM(label: KeyFileLabel, bytes: Uint8Array): Uint8Array {
  const lines = base64pad.baseEncode(bytes).match(/.{1,64}/g) ?? [];
  return encode(
    [`-----BEGIN ${label}-----`, ...lines, `-----END ${label}-----`].join(
      "\n",
    ),
  );
}

/**
 * Decodes the key-file blocks in `input`, ignoring any text around them. A
 * body is standard padded base64, or the same preceded by the multibase
 * prefix `M`. Padded base64 always has a multiple of four characters, so a
 * body with one more than that carries the prefix.
 *
 * @throws If `input` holds no block, a block of another kind or a damaged
 *   one, two blocks of one label, an ML-DSA-65 seed block before a PKCS#8
 *   block, or a body of any other form.
 */
export function readKeyFile(
  input: Uint8Array,
):
  | { pkcs8: Uint8Array; mldsa65Seed?: Uint8Array }
  | { pkcs8?: undefined; mldsa65Seed: Uint8Array } {
  const text = decode(input);
  const blocks = [...text.matchAll(PEM_BLOCK)];
  // A block this cannot read, a damaged one among them, would otherwise be
  // skipped, and the file read as a different identity than it holds. A
  // marker is a BEGIN after a dash and nothing but punctuation, damaged or
  // not; a BEGIN in the text around the blocks is not one.
  if (
    (text.match(/-[^A-Za-z0-9\s]*BEGIN/g) ?? []).length !== blocks.length ||
    (text.match(/-[^A-Za-z0-9\s]*END/g) ?? []).length !== blocks.length
  ) {
    throw new SyntaxError("The input holds a PEM block that is not a key.");
  }
  const found: { pkcs8?: Uint8Array; mldsa65Seed?: Uint8Array } = {};
  for (const [, label, rawBody] of blocks) {
    const field = label === PKCS8_LABEL ? "pkcs8" : "mldsa65Seed";
    if (field === "pkcs8" && found.mldsa65Seed !== undefined) {
      throw new SyntaxError(
        `The ${MLDSA65_SEED_LABEL} block comes before the ${PKCS8_LABEL} ` +
          "block it belongs to.",
      );
    }
    if (found[field] !== undefined) {
      throw new SyntaxError(`The input holds two ${label} blocks.`);
    }
    let body = rawBody.replace(/\s/g, "");
    if (body.length % 4 === 1 && body.startsWith("M")) body = body.slice(1);
    if (!PADDED_BASE64.test(body)) {
      throw new SyntaxError("The PEM body is not padded base64.");
    }
    const decoded = base64pad.baseDecode(body);
    if (field === "mldsa65Seed" && decoded.length !== 32) {
      throw new SyntaxError(
        `An ML-DSA-65 seed is 32 bytes; this one is ${decoded.length}.`,
      );
    }
    found[field] = decoded;
  }
  if (found.pkcs8 !== undefined) {
    return { pkcs8: found.pkcs8, mldsa65Seed: found.mldsa65Seed };
  }
  if (found.mldsa65Seed !== undefined) {
    return { mldsa65Seed: found.mldsa65Seed };
  }
  throw new SyntaxError("The input holds no key-file PEM block.");
}
