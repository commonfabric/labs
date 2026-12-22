/**
 * Key files: the PEM text an identity's seed is kept in on disk, in an
 * environment variable, or in a secret manager. A key file is one
 * `COMMONFABRIC ML-DSA-65 SEED` block holding a 32-byte seed.
 * `docs/specs/hybrid-identity.md` ("Key files and stored keys") specifies them.
 */

import { decode, encode } from "@commonfabric/text/utf8";
import { base64pad } from "multiformats/bases/base64";

import { SEED_LENGTH } from "./principal.ts";

/** The PEM label of an ML-DSA-65 principal's seed. */
export const MLDSA65_SEED_LABEL = "COMMONFABRIC ML-DSA-65 SEED";

/** A seed block, capturing its body. */
const PEM_BLOCK = new RegExp(
  `^-----BEGIN ${MLDSA65_SEED_LABEL}-----` +
    `([^-]*)-----END ${MLDSA65_SEED_LABEL}-----$`,
);

/** Padded base64: groups of four characters, the last ending in `=` or `==`. */
const PADDED_BASE64 =
  /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

/**
 * Encodes `seed` as a key file, as RFC 7468 describes a PEM block: padded
 * base64 in lines of 64 characters between the two marker lines.
 */
export function toKeyFile(seed: Uint8Array): Uint8Array {
  const lines = base64pad.baseEncode(seed).match(/.{1,64}/g) ?? [];
  return encode(
    [
      `-----BEGIN ${MLDSA65_SEED_LABEL}-----`,
      ...lines,
      `-----END ${MLDSA65_SEED_LABEL}-----`,
    ].join("\n"),
  );
}

/**
 * Decodes the seed a key file holds. Whitespace may surround the block.
 *
 * @throws If `input` is anything but one seed block whose body is padded
 *   base64 of 32 bytes.
 */
export function readKeyFile(input: Uint8Array): Uint8Array {
  const block = PEM_BLOCK.exec(decode(input).trim());
  if (block === null) {
    throw new SyntaxError(
      `A key file is one ${MLDSA65_SEED_LABEL} block and nothing else.`,
    );
  }
  const body = block[1].replace(/\s/g, "");
  if (!PADDED_BASE64.test(body)) {
    throw new SyntaxError("The PEM body is not padded base64.");
  }
  const seed = base64pad.baseDecode(body);
  if (seed.length !== SEED_LENGTH) {
    throw new SyntaxError(
      `An ML-DSA-65 seed is ${SEED_LENGTH} bytes; this one is ${seed.length}.`,
    );
  }
  return seed;
}
