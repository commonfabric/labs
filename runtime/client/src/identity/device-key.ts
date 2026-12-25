/** Device signing keys that the browser holds and scripts cannot read. */

import { isPlainObject } from "@commonfabric/js-values/types";

import { coseSign1 } from "@commonfabric/identity/cose";
import {
  coseSigningInput,
  deriveXi,
  didFromPublicKey,
  PUBLIC_KEY_LENGTH,
  SigningKey,
} from "@commonfabric/identity/principal";

const algorithm = "ML-DSA-65";

/**
 * What a page stores for a `DeviceKey`. Structured cloning copies the handle
 * to the private key, and never the private key itself.
 */
export interface DeviceKeyRecord {
  /** The private key, which WebCrypto refuses to export. */
  privateKey: CryptoKey;

  /** The public key that verifies its signatures. */
  publicKey: Uint8Array<ArrayBuffer>;
}

/** Runs `make`, returning `undefined` where WebCrypto has no ML-DSA-65. */
async function whereSupported<T>(make: () => Promise<T>) {
  try {
    return await make();
  } catch (error) {
    if (error instanceof DOMException && error.name === "NotSupportedError") {
      return undefined;
    }
    throw error;
  }
}

/** Encodes `bytes` as a JWK member. */
function base64url(bytes: Uint8Array) {
  return bytes.toBase64({ alphabet: "base64url", omitPadding: true });
}

/** Whether `value` is a private ML-DSA-65 key that scripts cannot read. */
function isHeldKey(value: unknown): value is CryptoKey {
  return value instanceof CryptoKey && value.type === "private" &&
    !value.extractable && value.algorithm.name === algorithm &&
    value.usages.includes("sign");
}

/**
 * An ML-DSA-65 key whose private part stays inside WebCrypto. A script that
 * holds one can sign with it, and cannot copy the key to use elsewhere. It
 * makes the signatures `SigningKey` makes, asynchronously.
 */
export class DeviceKey {
  readonly #private: CryptoKey;
  readonly #public: Uint8Array<ArrayBuffer>;
  readonly #did: string;

  private constructor(
    privateKey: CryptoKey,
    publicKey: Uint8Array<ArrayBuffer>,
  ) {
    this.#private = privateKey;
    this.#public = publicKey;
    this.#did = didFromPublicKey(publicKey);
  }

  /** The public key, which a caller may keep and send. */
  get publicKey() {
    return this.#public.slice();
  }

  /** The key's identifier, which a delegation names as its delegate. */
  get did() {
    return this.#did;
  }

  /** The record to store, which `DeviceKey.restore()` reads. */
  get record(): DeviceKeyRecord {
    return { privateKey: this.#private, publicKey: this.publicKey };
  }

  /**
   * Signs `statement` as `SigningKey.signCose()` does.
   *
   * @throws {Error} For a statement in the reserved namespace.
   */
  async signCose(statement: Uint8Array) {
    return new Uint8Array(
      await crypto.subtle.sign(
        algorithm,
        this.#private,
        coseSigningInput(statement),
      ),
    );
  }

  /**
   * Signs `statement` and returns the tagged `COSE_Sign1` with a detached
   * payload.
   */
  async signCoseSign1(statement: Uint8Array) {
    return coseSign1(await this.signCose(statement));
  }

  /**
   * Makes a new key.
   *
   * @returns The key, or `undefined` where WebCrypto has no ML-DSA-65.
   */
  static async generate() {
    return await whereSupported(async () => {
      const pair = await crypto.subtle.generateKey(
        algorithm,
        false,
        ["sign", "verify"],
      ) as CryptoKeyPair;
      const publicKey = await crypto.subtle.exportKey(
        "raw-public" as "raw",
        pair.publicKey,
      );
      return new DeviceKey(pair.privateKey, new Uint8Array(publicKey));
    });
  }

  /**
   * Takes over the key an identity seed derives, with the same identifier, so
   * that a delegation to it still holds. The caller erases the seed.
   *
   * @returns The key, or `undefined` where WebCrypto has no ML-DSA-65.
   */
  static async fromSeed(seed: Uint8Array<ArrayBuffer>) {
    const { publicKey } = new SigningKey(seed);
    return await whereSupported(async () => {
      // Every engine knows this format, so one without the algorithm reports
      // the algorithm as the unsupported part. The import also checks that
      // the two parts belong together.
      const privateKey = await crypto.subtle.importKey(
        "jwk",
        {
          kty: "AKP",
          alg: algorithm,
          pub: base64url(publicKey),
          priv: base64url(deriveXi(seed)),
        } as JsonWebKey,
        algorithm,
        false,
        ["sign"],
      );
      return new DeviceKey(privateKey, new Uint8Array(publicKey));
    });
  }

  /**
   * Reads a stored record.
   *
   * @throws {Error} When the record does not hold a private key that scripts
   *   cannot read, and a public key.
   */
  static restore(record: unknown) {
    if (
      !isPlainObject(record) || !isHeldKey(record.privateKey) ||
      !(record.publicKey instanceof Uint8Array) ||
      record.publicKey.length !== PUBLIC_KEY_LENGTH
    ) throw new Error("Invalid stored device key");
    return new DeviceKey(record.privateKey, new Uint8Array(record.publicKey));
  }
}

/** A key that signs the statements of a session. */
export type SessionKey = SigningKey | DeviceKey;

/**
 * What an operation that signs with a `K` returns. A `SigningKey` signs at
 * once, and a `DeviceKey` answers with a promise.
 */
export type Signs<K extends SessionKey, T> = K extends SigningKey ? T
  : Promise<T>;

/**
 * Signs `statement` as `signCose()` does and passes the signature to `finish`,
 * before returning where `key` signs at once.
 *
 * @throws {Error} For a statement in the reserved namespace. With a
 *   `DeviceKey` the promise rejects instead.
 */
export function signWith<K extends SessionKey, T>(
  key: K,
  statement: Uint8Array,
  finish: (signature: Uint8Array<ArrayBuffer>) => T,
): Signs<K, T> {
  const signature = key.signCose(statement);
  return (signature instanceof Promise
    ? signature.then(finish)
    : finish(signature)) as Signs<K, T>;
}
