import { decode, encode } from "@commonfabric/text/utf8";
import * as ed25519 from "@noble/ed25519";
import { varint } from "multiformats";
import { base58btc } from "multiformats/bases/base58";
import { base64pad } from "multiformats/bases/base64";

import { DID_KEY_PREFIX, DIDKey } from "../did.ts";

export const ED25519_ALG = "Ed25519";
const ED25519_CODE = 0xed;
const ED25519_PUB_KEY_RAW_SIZE = 32;
const ED25519_PUB_KEY_TAG_SIZE = varint.encodingLength(ED25519_CODE);
const ED25519_PUB_KEY_TAGGED_SIZE = ED25519_PUB_KEY_RAW_SIZE +
  ED25519_PUB_KEY_TAG_SIZE;
const DID_KEY_PREFIX_SIZE = DID_KEY_PREFIX.length;

// 0x302e020100300506032b657004220420
// via https://stackoverflow.com/a/79135112
const PKCS8_PREFIX = new Uint8Array([
  48,
  46,
  2,
  1,
  0,
  48,
  5,
  6,
  3,
  43,
  101,
  112,
  4,
  34,
  4,
  32,
]);

function arrayEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function pkcs8ToEd25519Raw(pkcs8: Uint8Array): Uint8Array {
  if (pkcs8.length !== (PKCS8_PREFIX.length + ED25519_PUB_KEY_RAW_SIZE)) {
    throw new Error("Invalid key length.");
  }
  if (!arrayEqual(pkcs8.subarray(0, 16), PKCS8_PREFIX)) {
    throw new Error("Invalid key prefix.");
  }
  return new Uint8Array(pkcs8.subarray(16, 48));
}

// Private Ed25519 keys cannot be imported into Subtle Crypto in "raw" format.
// Convert to "pkcs8" before doing so.
//
// @AUDIT
// via https://stackoverflow.com/a/79135112
export function ed25519RawToPkcs8(rawPrivateKey: Uint8Array): Uint8Array {
  return new Uint8Array([...PKCS8_PREFIX, ...rawPrivateKey]);
}

// Generates a new random key in pkcs8 format, pem encoded.
export function generateEd25519Pkcs8(): Uint8Array {
  return ed25519RawToPkcs8(ed25519.utils.randomSecretKey());
}

const BEGIN_PRIVATE_KEY = "-----BEGIN PRIVATE KEY-----";
const END_PRIVATE_KEY = "-----END PRIVATE KEY-----";
const NEW_LINE = "\n";

/**
 * Encodes `input` as a PEM private key as RFC 7468 describes it: padded base64
 * in lines of 64 characters between the two marker lines.
 */
export function toPEM(input: Uint8Array): Uint8Array {
  const lines = base64pad.baseEncode(input).match(/.{1,64}/g) ?? [];
  return encode(
    [BEGIN_PRIVATE_KEY, ...lines, END_PRIVATE_KEY].join(NEW_LINE),
  );
}

/** The first private key block in a text, capturing its body. */
const PEM_BLOCK = new RegExp(
  `${BEGIN_PRIVATE_KEY}([\\s\\S]*?)${END_PRIVATE_KEY}`,
);

/** Padded base64: groups of four characters, the last ending in `=` or `==`. */
const PADDED_BASE64 =
  /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;

/**
 * Decodes the first PEM private key block in `input`, ignoring any text around
 * it. The body is standard padded base64, or the same preceded by the
 * multibase prefix `M`. Padded base64 always has a multiple of four
 * characters, so a body with one more than that carries the prefix. Input
 * with no block, or a body of any other form, throws.
 */
export function fromPEM(input: Uint8Array): Uint8Array {
  const block = PEM_BLOCK.exec(decode(input));
  if (!block) throw new SyntaxError("The input holds no PEM private key.");
  let body = block[1].replace(/\s/g, "");
  if (body.length % 4 === 1 && body.startsWith("M")) body = body.slice(1);
  if (!PADDED_BASE64.test(body)) {
    throw new SyntaxError("The PEM body is not padded base64.");
  }
  return base64pad.baseDecode(body);
}

// Convert public key bytes into a `did:key:z...`.
export function bytesToDid(publicKey: Uint8Array): DIDKey {
  const bytes = new Uint8Array(ED25519_PUB_KEY_TAGGED_SIZE);
  varint.encodeTo(ED25519_CODE, bytes);
  bytes.set(publicKey, ED25519_PUB_KEY_TAG_SIZE);
  return `${DID_KEY_PREFIX}${base58btc.encode(bytes)}`;
}

// Only successful canonical encodings are retained. Canonicality is immutable;
// authority, signatures, leases and ACL decisions are checked by their callers.
const canonicalDids = new Set<DIDKey>();
const CANONICAL_DID_CACHE_LIMIT = 4096;

/** The shape of an Ed25519 `did:key`: the multicodec prefix and 32 bytes, base58btc. */
const ED25519_DID_SHAPE = /^did:key:z6Mk[1-9A-HJ-NP-Za-km-z]{44}$/;

/**
 * Whether a value has the shape of an Ed25519 `did:key`, without decoding its
 * point. A string of this shape may still name no valid key, so it suits a
 * check run often, such as on every engine turn, where
 * {@link isCanonicalEd25519DID} runs before anything is created for it.
 */
export function hasEd25519DIDShape(value: unknown): value is DIDKey {
  return typeof value === "string" && ED25519_DID_SHAPE.test(value);
}

/** Whether a value is the canonical DID of one Ed25519 public key. */
export function isCanonicalEd25519DID(value: unknown): value is DIDKey {
  if (
    typeof value !== "string" || value.length > 64 ||
    !value.startsWith("did:key:z")
  ) return false;
  try {
    const did = value as DIDKey;
    if (canonicalDids.has(did)) return true;
    const bytes = didToBytes(did);
    const point = ed25519.Point.fromBytes(bytes);
    if (
      bytesToDid(bytes) !== did || !arrayEqual(point.toBytes(), bytes) ||
      point.isSmallOrder()
    ) return false;
    if (canonicalDids.size >= CANONICAL_DID_CACHE_LIMIT) {
      canonicalDids.delete(canonicalDids.values().next().value!);
    }
    canonicalDids.add(did);
    return true;
  } catch {
    return false;
  }
}

// Convert DID key into public key bytes.
export function didToBytes(did: DIDKey): Uint8Array {
  const bytes = base58btc.decode(did.slice(DID_KEY_PREFIX_SIZE));
  const [code] = varint.decode(bytes);
  if (code !== ED25519_CODE) {
    throw new RangeError(
      `Unsupported key algorithm expected 0x${
        ED25519_CODE.toString(
          16,
        )
      }, instead of 0x${code.toString(16)}`,
    );
  }
  if (bytes.length !== ED25519_PUB_KEY_TAGGED_SIZE) {
    throw new RangeError(
      `Expected Uint8Array with byteLength ${ED25519_PUB_KEY_TAGGED_SIZE}, instead got Uint8Array with byteLength ${bytes.byteLength}`,
    );
  }
  return bytes.subarray(ED25519_PUB_KEY_TAG_SIZE);
}

export class AuthorizationError extends Error {
  override name = "AuthorizationError" as const;
}

// Returns whether ed25519 is supported in Web Crypto API.
// Supported implies:
//
// * WebCrypto ED25519 key implementation supported[1].
// * Can be serialized for IndexedDb[2][3].
// * Uses deterministic signatures as per RFC 8032[4].
//
// * [1] Webkit and Firefox implement WebCrypto (caveats below), and Chrome currently requires
//   "Experimental Web Features" flag enabled for ed25519 keys.
//   https://caniuse.com/mdn-api_subtlecrypto_generatekey_ed25519
// * [2] Firefox supports ed25519 keys, though cannot be serialized (stored in IndexedDB)
//   until v136 https://bugzilla.mozilla.org/show_bug.cgi?id=1939993.
// * [3] Deno carries a `CryptoKey` across one worker boundary whole: the clone
//   is a `CryptoKey` with its extractability and algorithm intact, and it
//   signs. A key that itself arrived that way does not survive a further
//   crossing -- it degrades to a plain object -- so a relay through two workers
//   loses what a single hop keeps. Cloning within a realm has no such limit,
//   which is the cloning this function checks, and that check is about Firefox
//   per [2].
//   https://github.com/denoland/deno/issues/12067#issuecomment-1975001079
// * [4] Safari/Webkit generates randomized signatures as per `draft-irtf-cfrg-det-sigs-with-noise`
//   https://datatracker.ietf.org/doc/draft-irtf-cfrg-det-sigs-with-noise/
export function isNativeEd25519Supported(): Promise<boolean> {
  nativeEd25519Support ??= hasEd25519Features(WEB_CRYPTO_ED25519);
  return nativeEd25519Support;
}

/** The answer `isNativeEd25519Supported()` found, once it has looked. */
let nativeEd25519Support: Promise<boolean> | undefined;

/** The operations `hasEd25519Features()` tries out on a platform. */
export interface Ed25519Platform {
  /** Generates a key pair that can sign, or throws if there is no Ed25519. */
  generateKey(): Promise<CryptoKeyPair>;

  /** Signs `payload` with `key`. */
  sign(key: CryptoKey, payload: Uint8Array): Promise<ArrayBuffer>;

  /** Clones `key` as storing it would, or throws if it cannot be. */
  clone(key: CryptoKey): unknown;
}

/** This platform's WebCrypto, as `hasEd25519Features()` tries it out. */
const WEB_CRYPTO_ED25519: Ed25519Platform = {
  generateKey: () => crypto.subtle.generateKey(ED25519_ALG, false, ["sign"]),
  sign: (key, payload) =>
    crypto.subtle.sign(ED25519_ALG, key, payload as BufferSource),
  clone: (key) => globalThis.structuredClone(key),
};

/**
 * Returns whether `platform` has the Ed25519 that `isNativeEd25519Supported()`
 * describes: it generates a key, signs deterministically with it, and clones
 * it. A step that throws means it does not.
 *
 * Note this does not test whether a cloned key can be rehydrated (that fails
 * in Deno if needed); the clone is checked so that Firefox keys can be saved
 * to storage.
 */
export async function hasEd25519Features(
  platform: Ed25519Platform,
): Promise<boolean> {
  try {
    const key = await platform.generateKey();
    const payload = new Uint8Array(32);
    const first = new Uint8Array(await platform.sign(key.privateKey, payload));
    const second = new Uint8Array(await platform.sign(key.privateKey, payload));
    if (!arrayEqual(first, second)) return false;
    platform.clone(key.privateKey);
    return true;
  } catch {
    return false;
  }
}
