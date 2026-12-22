import {
  FabricBytes,
  FabricKeyPair,
} from "@commonfabric/data-model/fabric-primitives";

import type {
  AsBytes,
  DIDPeer,
  Result,
  Signature,
  Signer,
  Verifier,
} from "./interface.ts";
import { readKeyFile, toKeyFile } from "./key-file.ts";
import { isPrincipalDID } from "./peer.ts";
import {
  deriveChildSeed,
  deriveSecret,
  didFromPublicKey,
  SEED_LENGTH,
  SigningKey,
  verifyHybridSignature,
} from "./principal.ts";
import { random } from "./utils.ts";

/**
 * The algorithm name an identity's key pair carries. Its public key is the
 * ML-DSA-65 public key, and its private key is the 32-byte seed that public
 * key's private key derives from.
 */
export const MLDSA65_ALG = "MLDSA65";

/**
 * An `Identity` is an ML-DSA-65 principal that can sign, named by the hash of
 * the ML-DSA-65 key its seed derives (`docs/specs/hybrid-identity.md`).
 * Further identities and secrets derive from its seed.
 */
export class Identity implements Signer<DIDPeer> {
  #seed: FabricBytes;
  #signingKey: SigningKey | undefined;
  #verifier: VerifierIdentity | undefined;

  /**
   * Constructs the identity whose seed is `seed`. Use the static factories
   * rather than this.
   *
   * @throws If `seed` is not 32 bytes long.
   */
  constructor(seed: FabricBytes) {
    if (seed.length !== SEED_LENGTH) {
      throw new RangeError(
        `An ML-DSA-65 seed is ${SEED_LENGTH} bytes; this one is ` +
          `${seed.length}.`,
      );
    }
    this.#seed = seed;
  }

  //
  // Instance members
  //

  /** This identity's verifier. */
  get verifier(): VerifierIdentity {
    this.#verifier ??= new VerifierIdentity(this.did());
    return this.#verifier;
  }

  /**
   * This identity's key pair, which is what stores and transports it: {@link
   * MLDSA65_ALG}, the ML-DSA-65 public key, and the seed.
   */
  get keyPair(): FabricKeyPair {
    return new FabricKeyPair(
      MLDSA65_ALG,
      new FabricBytes(this.#key().publicKey),
      this.#seed,
    );
  }

  /** This identity's DID. */
  did(): DIDPeer {
    return this.#key().did;
  }

  /**
   * Signs `payload` as this identity, giving the principal signature the
   * specification defines: the ML-DSA-65 key, then an ML-DSA-65 signature.
   * Refuses a payload that begins with the reserved `commonfabric/identity/`.
   */
  sign<T>(payload: AsBytes<T>): Promise<Result<Signature<T>, Error>> {
    try {
      return Promise.resolve({
        ok: this.#key().signHybrid(payload) as Signature<T>,
      });
    } catch (cause) {
      return Promise.resolve({ error: cause as Error });
    }
  }

  /** The identity that this identity's seed derives under `name`. */
  deriveChild(name: string): Identity {
    return Identity.fromSeed(deriveChildSeed(this.#seed.slice(), name));
  }

  /**
   * The 32-byte secret this identity derives under `label`, for a symmetric
   * key only its holder can recompute.
   */
  namedSecret(label: string): Uint8Array<ArrayBuffer> {
    return deriveSecret(this.#seed.slice(), label);
  }

  /** This identity's key file: its seed block. */
  toKeyFile(): Uint8Array {
    return toKeyFile(this.#seed.slice());
  }

  /**
   * Returns this identity's 32-byte seed, freshly copied: the exact inverse
   * of {@link fromSeed}.
   */
  toRaw(): Uint8Array {
    return this.#seed.slice();
  }

  /** The signing key the seed derives, expanded on first use. */
  #key(): SigningKey {
    this.#signingKey ??= new SigningKey(this.#seed.slice());
    return this.#signingKey;
  }

  //
  // Static members
  //

  /**
   * The identity whose seed is `seed`.
   *
   * @throws If `seed` is not 32 bytes long.
   */
  static fromSeed(
    seed: Uint8Array,
  ): Identity {
    return new Identity(new FabricBytes(seed));
  }

  /** Generates a new identity from random bytes. */
  static generate(): Identity {
    return Identity.fromSeed(random(SEED_LENGTH));
  }

  /**
   * The identity a key file holds (see `./key-file.ts`).
   *
   * @throws If `keyFile` is not a key file.
   */
  static fromKeyFile(
    keyFile: Uint8Array,
  ): Identity {
    return Identity.fromSeed(readKeyFile(keyFile));
  }

  /** Generates a new key file from random bytes. */
  static generateKeyFile(): Uint8Array {
    return toKeyFile(random(SEED_LENGTH));
  }

  /**
   * Reconstitutes an `Identity` from the key pair it hands out.
   *
   * @throws If `keyPair` is not an identity's key pair, or its public key is
   *   not its seed's.
   */
  static fromKeyPair(
    keyPair: FabricKeyPair,
  ): Identity {
    if (keyPair.algorithm !== MLDSA65_ALG || !keyPair.hasMaterial) {
      throw new Error(
        `Not an identity's key pair: it is for ${keyPair.algorithm}.`,
      );
    }
    const identity = Identity.fromSeed(keyPair.privateKeyBytes.slice());
    if (identity.did() !== didFromPublicKey(keyPair.publicKeyBytes.slice())) {
      throw new Error("The key pair's public key is not its seed's.");
    }
    return identity;
  }
}

/** The error a verifier returns for a signature that does not verify. */
export class AuthorizationError extends Error {
  override name = "AuthorizationError" as const;
}

/** A principal's verifier. */
export class VerifierIdentity implements Verifier<DIDPeer> {
  #did: DIDPeer;

  /**
   * Constructs an instance verifying signatures as `did`. Use {@link fromDid},
   * which checks `did`, rather than this.
   */
  constructor(did: DIDPeer) {
    this.#did = did;
  }

  /** Verifies `signature` as this principal's signature over `payload`. */
  verify(
    { payload, signature }: { payload: Uint8Array; signature: Uint8Array },
  ) {
    return verifyHybridSignature(this.#did, payload, signature)
      ? { ok: {} }
      : { error: new AuthorizationError("Invalid signature") };
  }

  /** This principal's DID. */
  did(): DIDPeer {
    return this.#did;
  }

  /**
   * The verifier of the principal `did`.
   *
   * @throws If `did` is not an ML-DSA-65 identifier.
   */
  static fromDid(did: string): VerifierIdentity {
    if (!isPrincipalDID(did)) {
      throw new RangeError(`${did} is not an ML-DSA-65 identifier.`);
    }
    return new VerifierIdentity(did);
  }
}
