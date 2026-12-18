import {
  FabricBytes,
  FabricKeyPair,
} from "@commonfabric/data-model/fabric-primitives";
import { encode } from "@commonfabric/text/utf8";
import { ed25519 } from "@noble/curves/ed25519.js";
import { concatBytes } from "@noble/hashes/utils.js";
import { base64pad } from "multiformats/bases/base64";

import {
  childSeed,
  didOfMldsa65Key,
  mldsa65XiFromSeed,
  namedSecret,
  SEED_LENGTH,
} from "./principals/mldsa65-principal.ts";
import { Mldsa65SigningKey } from "./principals/mldsa65.ts";
import {
  bindingStatement,
  isIdentityStatement,
  signAsPrincipal,
  verifyPrincipalSignature,
} from "./principals/principal-signature.ts";
import { type Ed25519CreateConfig, Ed25519Signer } from "./ed25519/index.ts";
import {
  AuthorizationError,
  bytesToDid,
  didToBytes,
  ED25519_ALG,
  ed25519RawToPkcs8,
  pkcs8ToEd25519Raw,
} from "./ed25519/utils.ts";
import type {
  AsBytes,
  DIDKey,
  DIDPeer,
  PrincipalDID,
  Result,
  Signature,
  SignatureKind,
  Signer,
  Verifier,
} from "./interface.ts";
import {
  MLDSA65_SEED_LABEL,
  PKCS8_LABEL,
  readKeyFile,
  toPEM,
} from "./key-file.ts";
import { isPrincipalDID } from "./principal.ts";
import { hash, random } from "./utils.ts";

/**
 * The algorithm name an ML-DSA-65 principal's key pair carries. Its public key
 * is the ML-DSA-65 public key, and its private key is the 32-byte seed that
 * public key's private key derives from.
 */
export const MLDSA65_ALG = "MLDSA65";

/**
 * The algorithm name the key pair of an Ed25519 principal that binds an
 * ML-DSA-65 key carries. Its public key is the Ed25519 public key, and its
 * private key is the 32-byte Ed25519 seed followed by the 32-byte ML-DSA-65
 * seed, so that a worker or a key store it travels to can sign with both.
 */
export const BOUND_ED25519_ALG = "Ed25519+MLDSA65";

/**
 * How an Ed25519 principal signs when its creator does not say: `"ed25519"`
 * signs with its Ed25519 key alone, and `"mldsa65"` signs with its ML-DSA-65
 * key in the bound form. It stays `"ed25519"` until every verifier accepts
 * ML-DSA-65 keys, the first step of the rollout `docs/specs/hybrid-identity.md`
 * describes.
 */
const DEFAULT_ED25519_PRINCIPAL_SIGNING: Ed25519PrincipalSigning = "ed25519";

/** How an Ed25519 principal signs; see {@link IdentityCreateConfig}. */
export type Ed25519PrincipalSigning = "ed25519" | "mldsa65";

/** Creation options used in `Identity` instantiation. */
export interface IdentityCreateConfig extends Ed25519CreateConfig {
  /**
   * How an Ed25519 principal signs: with its Ed25519 key alone, or with its
   * ML-DSA-65 key, in the bound form that carries the binding statement.
   * Signing with its ML-DSA-65 key needs {@link mldsa65Seed}.
   */
  ed25519Signing?: Ed25519PrincipalSigning;

  /**
   * The seed of the ML-DSA-65 key an Ed25519 principal binds. It is a seed of
   * its own, never the principal's Ed25519 seed, which may have crossed a
   * network protected only by classical cryptography; it must never have
   * crossed one (`docs/specs/hybrid-identity.md`, "Where an ML-DSA-65 seed
   * comes from").
   */
  mldsa65Seed?: Uint8Array;
}

/**
 * An `Identity` is a principal that can sign: either an ML-DSA-65 principal,
 * named by the hash of the ML-DSA-65 key its seed derives, or an Ed25519
 * principal, named by its Ed25519 public key, which may also hold the seed of
 * an ML-DSA-65 key it has bound and signs with instead.
 * `docs/specs/hybrid-identity.md` specifies both.
 *
 * Further identities and secrets derive from an identity's ML-DSA-65 seed.
 */
export class Identity<ID extends PrincipalDID = PrincipalDID>
  implements Signer<ID> {
  #did: ID;
  #ed25519: Ed25519Signer<DIDKey> | undefined;
  #ed25519Seed: FabricBytes | undefined;
  #mldsa65Seed: FabricBytes | undefined;
  #signsWithMldsa65: boolean;
  #signingKey: Mldsa65SigningKey | undefined;
  #bindingSignature: Promise<Uint8Array> | undefined;
  #verifier: VerifierIdentity<ID> | undefined;

  /**
   * Constructs an instance. An Ed25519 principal passes its `ed25519` signer,
   * its `ed25519Seed` when the signer holds material, and the `mldsa65Seed` of
   * the ML-DSA-65 key it binds, if any; an ML-DSA-65 principal passes its
   * `mldsa65Seed` alone. Use the static factories rather than this.
   *
   * @throws If a seed the principal needs is missing, or `mldsa65Seed` is not
   *   32 bytes long.
   */
  constructor(
    { ed25519, ed25519Seed, mldsa65Seed, signsWithMldsa65 }: {
      ed25519?: Ed25519Signer<DIDKey>;
      ed25519Seed?: FabricBytes;
      mldsa65Seed?: FabricBytes;
      signsWithMldsa65: boolean;
    },
  ) {
    if (
      mldsa65Seed === undefined &&
      (ed25519 === undefined || signsWithMldsa65)
    ) {
      throw new Error(
        "An identity signing with an ML-DSA-65 key needs its seed.",
      );
    }
    if (mldsa65Seed !== undefined && mldsa65Seed.length !== SEED_LENGTH) {
      throw new RangeError(
        `An ML-DSA-65 seed is ${SEED_LENGTH} bytes; this one is ` +
          `${mldsa65Seed.length}.`,
      );
    }
    if (
      ed25519 !== undefined && mldsa65Seed !== undefined &&
      ed25519Seed === undefined
    ) {
      throw new Error(
        "An Ed25519 principal binding an ML-DSA-65 key needs its own seed as well.",
      );
    }
    this.#ed25519 = ed25519;
    this.#ed25519Seed = ed25519Seed;
    this.#mldsa65Seed = mldsa65Seed;
    this.#signsWithMldsa65 = ed25519 === undefined || signsWithMldsa65;
    // An ML-DSA-65 principal is the only kind without an Ed25519 signer.
    this.#did = (ed25519?.did() ??
      didOfMldsa65Key(this.#mldsa65SigningKey().publicKey)) as ID;
  }

  //
  // Instance members
  //

  /** This identity's verifier, accepting what it accepts before cut-over. */
  get verifier(): VerifierIdentity<ID> {
    this.#verifier ??= new VerifierIdentity(this.#did, BEFORE_CUT_OVER);
    return this.#verifier;
  }

  /**
   * This identity's key pair, which is what stores and transports it. An
   * Ed25519 principal that binds an ML-DSA-65 key carries {@link
   * BOUND_ED25519_ALG} and both its seeds. Any other Ed25519 principal's is its
   * Ed25519 signer's: the seed as material for a noble signer, or
   * non-extractable WebCrypto handles for a native one, which reconstitute as
   * an Ed25519 principal with no seed. An ML-DSA-65 principal's carries {@link
   * MLDSA65_ALG}, the ML-DSA-65 public key, and the seed.
   */
  get keyPair(): FabricKeyPair {
    if (this.#ed25519) {
      return this.#mldsa65Seed === undefined ||
          this.#ed25519Seed === undefined
        ? this.#ed25519.keyPair
        : new FabricKeyPair(
          BOUND_ED25519_ALG,
          new FabricBytes(didToBytes(this.#ed25519.did()).slice()),
          new FabricBytes(
            concatBytes(
              this.#ed25519Seed.slice(),
              this.#mldsa65Seed.slice(),
            ),
          ),
        );
    }
    return new FabricKeyPair(
      MLDSA65_ALG,
      new FabricBytes(this.#mldsa65SigningKey().publicKey),
      this.#requireMldsa65Seed(),
    );
  }

  /** Whether this identity is an ML-DSA-65 principal. */
  get isMldsa65Principal(): boolean {
    return this.#ed25519 === undefined;
  }

  /** @inheritDoc */
  get signatureKind(): SignatureKind {
    return this.#signsWithMldsa65 ? "mldsa65" : "ed25519";
  }

  /**
   * The identifier of this identity's ML-DSA-65 key, or `undefined` for an
   * Ed25519 principal that holds no ML-DSA-65 seed. For an ML-DSA-65 principal
   * it is the principal's own DID.
   */
  get mldsa65Did(): PrincipalDID | undefined {
    return this.#mldsa65Seed === undefined
      ? undefined
      : didOfMldsa65Key(this.#mldsa65SigningKey().publicKey);
  }

  /** This identity's DID. */
  did(): ID {
    return this.#did;
  }

  /**
   * Signs `payload` as this identity, giving the principal signature the
   * specification defines: the ML-DSA-65 key and an ML-DSA-65 signature,
   * followed for an Ed25519 principal by the binding statement's signature; or,
   * for an Ed25519 principal not signing with its ML-DSA-65 key, an Ed25519
   * signature. Refuses a payload that begins as an identity statement does,
   * since a signature over a binding or replacement statement would hand this
   * principal's authority to whatever ML-DSA-65 key it named.
   */
  async sign<T>(payload: AsBytes<T>): Promise<Result<Signature<T>, Error>> {
    if (isIdentityStatement(payload)) {
      return {
        error: new Error("An identity signs no identity statement on request."),
      };
    }
    try {
      if (!this.#signsWithMldsa65) return await this.#ed25519!.sign(payload);
      const signature = signAsPrincipal(
        this.#mldsa65SigningKey(),
        this.#did,
        payload,
      );
      if (this.#ed25519 === undefined) {
        return { ok: signature as Signature<T> };
      }
      const binding = await this.#bindingStatementSignature();
      return { ok: concatBytes(signature, binding) as Signature<T> };
    } catch (cause) {
      return { error: cause as Error };
    }
  }

  /**
   * Derives the ML-DSA-65 principal that this identity's ML-DSA-65 seed gives
   * under `name`, by HKDF.
   *
   * @throws If this identity holds no ML-DSA-65 seed.
   */
  deriveChild<ID extends PrincipalDID>(name: string): Promise<Identity<ID>> {
    return Promise.resolve(
      Identity.fromMldsa65Seed<ID>(
        childSeed(this.#requireMldsa65Seed().slice(), name),
      ),
    );
  }

  /**
   * The Ed25519 `did:key` of the key derived as the SHA-256 hash of this
   * Ed25519 principal's signature over `name`. That derivation gave the
   * addresses of legacy spaces and of the replica service's spaces, and this
   * recomputes them; the key it derives must sign nothing, and no new
   * identifier is to be made this way. The signature must be deterministic,
   * which every Ed25519 signer this package makes is.
   *
   * @throws If this identity is an ML-DSA-65 principal.
   */
  async legacyDerivedDid(name: string): Promise<DIDKey> {
    if (this.#ed25519 === undefined) {
      throw new Error("Only an Ed25519 principal has legacy derivations.");
    }
    const message = encode(name);
    if (isIdentityStatement(message)) {
      throw new Error("An identity signs no identity statement on request.");
    }
    const { ok: signed, error } = await this.#ed25519.sign(message);
    if (error) throw error;
    return bytesToDid(ed25519.getPublicKey(await hash(signed)));
  }

  /**
   * The 32-byte secret this identity derives under `label`, for a symmetric
   * key only its holder can recompute: from its ML-DSA-65 seed, or from an
   * Ed25519 principal's Ed25519 seed while it holds no ML-DSA-65 seed.
   *
   * @throws If this identity holds neither seed.
   */
  namedSecret(label: string): Uint8Array<ArrayBuffer> {
    const seed = this.#mldsa65Seed ?? this.#ed25519Seed;
    if (seed === undefined) throw new Error(NO_SEED);
    return namedSecret(seed.slice(), label);
  }

  /**
   * This identity's key file: for an Ed25519 principal, its PKCS#8 block,
   * followed by its ML-DSA-65 seed block when it holds one; for an ML-DSA-65
   * principal, its ML-DSA-65 seed block.
   *
   * @throws If this identity holds no seed to write.
   */
  toKeyFile(): Uint8Array {
    if (this.#ed25519 === undefined) {
      return toPEM(
        MLDSA65_SEED_LABEL,
        this.#requireMldsa65Seed().slice(),
      );
    }
    if (this.#ed25519Seed === undefined) throw new Error(NO_SEED);
    return keyFile(this.#ed25519Seed.slice(), this.#mldsa65Seed?.slice());
  }

  /**
   * Returns this identity's own 32-byte seed, freshly copied: the exact
   * inverse of {@link fromRaw} for an Ed25519 principal, and of
   * {@link fromMldsa65Seed} for an ML-DSA-65 principal.
   *
   * @throws If this identity holds no such seed.
   */
  toRaw(): Uint8Array {
    const seed = this.#ed25519 === undefined
      ? this.#mldsa65Seed
      : this.#ed25519Seed;
    if (seed === undefined) throw new Error(NO_SEED);
    return seed.slice();
  }

  /** The signing key the ML-DSA-65 seed derives, expanded on first use. */
  #mldsa65SigningKey(): Mldsa65SigningKey {
    this.#signingKey ??= new Mldsa65SigningKey(
      mldsa65XiFromSeed(this.#requireMldsa65Seed().slice()),
    );
    return this.#signingKey;
  }

  /**
   * The Ed25519 signature of this principal's binding statement, made once
   * and kept, unless making it fails.
   */
  #bindingStatementSignature(): Promise<Uint8Array> {
    this.#bindingSignature ??= (async () => {
      const { ok, error } = await this.#ed25519!.sign(
        bindingStatement(this.#ed25519!.did(), this.mldsa65Did!),
      );
      if (error) {
        this.#bindingSignature = undefined;
        throw error;
      }
      return ok;
    })();
    return this.#bindingSignature;
  }

  #requireMldsa65Seed(): FabricBytes {
    if (this.#mldsa65Seed === undefined) {
      throw new Error("This identity holds no ML-DSA-65 seed.");
    }
    return this.#mldsa65Seed;
  }

  //
  // Static members
  //

  /**
   * The Ed25519 principal whose Ed25519 private key, and seed, is
   * `rawPrivateKey`, binding the ML-DSA-65 key of `config.mldsa65Seed` if
   * given.
   */
  static async fromRaw<ID extends PrincipalDID = DIDKey>(
    rawPrivateKey: Uint8Array,
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    return Identity.#ed25519Principal(
      await Ed25519Signer.fromRaw<DIDKey>(rawPrivateKey, config),
      new FabricBytes(rawPrivateKey),
      config,
    );
  }

  /**
   * The ML-DSA-65 principal whose seed is `seed`.
   *
   * @throws If `seed` is not 32 bytes long.
   */
  static fromMldsa65Seed<ID extends PrincipalDID = DIDPeer>(
    seed: Uint8Array,
  ): Identity<ID> {
    return new Identity<ID>({
      mldsa65Seed: new FabricBytes(seed),
      signsWithMldsa65: true,
    });
  }

  /**
   * Generates a new Ed25519 principal from random bytes. A native WebCrypto
   * signer keeps its key non-extractable, so the principal it gives has no
   * seed.
   */
  static async generate<ID extends PrincipalDID = DIDKey>(
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    // An identity binding an ML-DSA-65 key needs its Ed25519 seed in hand,
    // which only a noble key gives; an explicit WebCrypto request then fails
    // loudly in the constructor.
    const signer = await Ed25519Signer.generate<DIDKey>(
      config.mldsa65Seed !== undefined &&
        config.implementation === undefined
        ? { ...config, implementation: "noble" }
        : config,
    );
    return Identity.#ed25519Principal(
      signer,
      signer.keyPair.hasMaterial ? signer.keyPair.privateKeyBytes : undefined,
      config,
    );
  }

  /** Generates a new ML-DSA-65 principal from random bytes. */
  static generateMldsa65<ID extends PrincipalDID = DIDPeer>(): Identity<
    ID
  > {
    return Identity.fromMldsa65Seed(random(SEED_LENGTH));
  }

  /**
   * Generates a new Ed25519 principal from a fresh 24-word BIP-39 phrase,
   * whose entropy is the seed, and returns it with the phrase.
   */
  static async generateMnemonic<ID extends PrincipalDID = DIDKey>(
    config: IdentityCreateConfig = {},
  ): Promise<[Identity<ID>, string]> {
    const [, mnemonic] = await Ed25519Signer.generateMnemonic({
      implementation: "noble",
    });
    return [await Identity.fromMnemonic(mnemonic, config), mnemonic];
  }

  /**
   * The identity a key file holds (see `./key-file.ts`): an Ed25519 principal
   * for a PKCS#8 block, binding the ML-DSA-65 key of an ML-DSA-65 seed block
   * beside it; an ML-DSA-65 principal for an ML-DSA-65 seed block alone.
   *
   * @throws If `keyFile` holds neither kind of block, or its ML-DSA-65 seed
   *   is not 32 bytes long.
   */
  static async fromKeyFile<ID extends PrincipalDID>(
    keyFile: Uint8Array,
    config: Omit<IdentityCreateConfig, "mldsa65Seed"> = {},
  ): Promise<Identity<ID>> {
    const { pkcs8, mldsa65Seed } = readKeyFile(keyFile);
    // The file alone decides the ML-DSA-65 seed, so one in `config` is
    // overwritten, with `undefined` when the file holds none.
    return pkcs8 === undefined
      ? Identity.fromMldsa65Seed(mldsa65Seed)
      : await Identity.fromRaw(pkcs8ToEd25519Raw(pkcs8), {
        ...config,
        mldsa65Seed,
      });
  }

  /**
   * Generates a new key file from random bytes: an Ed25519 principal's PKCS#8
   * block with a fresh ML-DSA-65 seed block beside it, or, with `mldsa65Did`,
   * an ML-DSA-65 principal's seed block.
   */
  static generateKeyFile(
    { mldsa65Did = false }: { mldsa65Did?: boolean } = {},
  ): Uint8Array {
    return mldsa65Did
      ? toPEM(MLDSA65_SEED_LABEL, random(SEED_LENGTH))
      : keyFile(random(SEED_LENGTH), random(SEED_LENGTH));
  }

  /** The Ed25519 principal whose seed is the entropy of `mnemonic`. */
  static async fromMnemonic<ID extends PrincipalDID = DIDKey>(
    mnemonic: string,
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    // A noble signer gives up the phrase's entropy; `config` says what holds
    // the key made from it.
    const { keyPair } = await Ed25519Signer.fromMnemonic(mnemonic, {
      implementation: "noble",
    });
    return await Identity.fromRaw(keyPair.privateKeyBytes.slice(), config);
  }

  /** The Ed25519 principal whose seed is the SHA-256 hash of `passphrase`. */
  static async fromPassphrase<ID extends PrincipalDID = DIDKey>(
    passphrase: string,
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    return await Identity.fromRaw(await hash(encode(passphrase)), config);
  }

  /** The Ed25519 principal whose seed is `stringKey`, in padded base64. */
  static fromString<ID extends PrincipalDID = DIDKey>(
    stringKey: string,
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    return Identity.fromRaw(base64pad.decode(stringKey), config);
  }

  /** Reconstitutes an `Identity` from the key pair it hands out. */
  static async fromKeyPair<ID extends PrincipalDID>(
    keyPair: FabricKeyPair,
    config: IdentityCreateConfig = {},
  ): Promise<Identity<ID>> {
    if (keyPair.algorithm === MLDSA65_ALG) {
      const identity = Identity.fromMldsa65Seed<ID>(
        keyPair.privateKeyBytes.slice(),
      );
      if (
        identity.did() !== didOfMldsa65Key(keyPair.publicKeyBytes.slice())
      ) {
        throw new Error("The key pair's public key is not its seed's.");
      }
      return identity;
    }
    if (keyPair.algorithm === BOUND_ED25519_ALG) {
      const seeds = keyPair.privateKeyBytes.slice();
      if (seeds.length !== 2 * SEED_LENGTH) {
        throw new Error(
          `A bound key pair's private key is ${2 * SEED_LENGTH} bytes; this ` +
            `one is ${seeds.length}.`,
        );
      }
      const identity = await Identity.fromRaw<ID>(
        seeds.subarray(0, SEED_LENGTH),
        { ...config, mldsa65Seed: seeds.subarray(SEED_LENGTH) },
      );
      if (identity.did() !== bytesToDid(keyPair.publicKeyBytes.slice())) {
        throw new Error("The key pair's public key is not its seed's.");
      }
      return identity;
    }
    if (keyPair.algorithm !== ED25519_ALG) {
      throw new Error(
        `Not an identity's key pair: it is for ${keyPair.algorithm}.`,
      );
    }
    return Identity.#ed25519Principal(
      await Ed25519Signer.fromKeyPair<DIDKey>(keyPair),
      keyPair.hasMaterial ? keyPair.privateKeyBytes : undefined,
      config,
    );
  }

  static #ed25519Principal<ID extends PrincipalDID>(
    signer: Ed25519Signer<DIDKey>,
    ed25519Seed: FabricBytes | undefined,
    config: IdentityCreateConfig,
  ): Identity<ID> {
    return new Identity({
      ed25519: signer,
      ed25519Seed,
      ...(config.mldsa65Seed === undefined
        ? {}
        : { mldsa65Seed: new FabricBytes(config.mldsa65Seed) }),
      signsWithMldsa65: (config.ed25519Signing ??
        DEFAULT_ED25519_PRINCIPAL_SIGNING) === "mldsa65",
    });
  }
}

/** What a method needing a seed throws when this identity holds none. */
const NO_SEED = "This identity holds no seed: it is held as WebCrypto handles.";

/**
 * An Ed25519 principal's key file: the PKCS#8 block of `ed25519Seed`, then,
 * when given, the ML-DSA-65 seed block of `mldsa65Seed`.
 */
function keyFile(
  ed25519Seed: Uint8Array,
  mldsa65Seed: Uint8Array | undefined,
): Uint8Array {
  const pkcs8 = toPEM(PKCS8_LABEL, ed25519RawToPkcs8(ed25519Seed));
  return mldsa65Seed === undefined ? pkcs8 : concatBytes(
    pkcs8,
    encode("\n"),
    toPEM(MLDSA65_SEED_LABEL, mldsa65Seed),
  );
}

/**
 * Which proofs a verifier counts as a principal's signature, which depends on
 * whether it has reached cut-over (`docs/specs/hybrid-identity.md`,
 * "Bindings"). An ML-DSA-65 principal's signature always counts.
 */
export interface VerificationPolicy {
  /** Whether a bare Ed25519 signature counts: true until cut-over. */
  readonly acceptEd25519: boolean;

  /**
   * Whether the binding of the Ed25519 principal `legacy` to the ML-DSA-65 key
   * `mldsa65Did` counts. A verifier that records bindings records this one
   * here, when it accepts it.
   */
  acceptBinding(legacy: DIDKey, mldsa65Did: PrincipalDID): boolean;
}

/**
 * The policy of a verifier before cut-over that keeps no record of bindings:
 * it accepts every proof a signature can make.
 */
export const BEFORE_CUT_OVER: VerificationPolicy = Object.freeze({
  acceptEd25519: true,
  acceptBinding: () => true,
});

/**
 * Whether `signature` is `principal`'s signature over `payload` under
 * `policy`. Completes synchronously, for a caller deciding inside a
 * synchronous transaction.
 */
export function verifySignatureSync(
  principal: string,
  payload: Uint8Array,
  signature: Uint8Array,
  policy: VerificationPolicy = BEFORE_CUT_OVER,
): boolean {
  const proof = verifyPrincipalSignature(principal, payload, signature);
  switch (proof?.kind) {
    case undefined:
      return false;
    case "mldsa65":
      return true;
    case "ed25519":
      return policy.acceptEd25519;
    case "bound":
      return policy.acceptBinding(proof.legacy, proof.mldsa65Did);
  }
}

/** A principal's verifier, under a {@link VerificationPolicy}. */
export class VerifierIdentity<ID extends PrincipalDID> implements Verifier<ID> {
  #did: ID;
  #policy: VerificationPolicy;

  /**
   * Constructs an instance verifying signatures as `did` under `policy`. Use
   * {@link fromDid}, which checks `did`, rather than this.
   */
  constructor(did: ID, policy: VerificationPolicy) {
    this.#did = did;
    this.#policy = policy;
  }

  /** Verifies `signature` as this principal's signature over `payload`. */
  verify(
    { payload, signature }: { payload: Uint8Array; signature: Uint8Array },
  ) {
    return verifySignatureSync(this.#did, payload, signature, this.#policy)
      ? { ok: {} }
      : { error: new AuthorizationError("Invalid signature") };
  }

  /** This principal's DID. */
  did(): ID {
    return this.#did;
  }

  /**
   * The verifier of the principal `did` under `policy`.
   *
   * @throws If `did` is neither an ML-DSA-65 identifier nor a canonical Ed25519
   *   `did:key`.
   */
  static fromDid<ID extends PrincipalDID>(
    did: ID,
    policy: VerificationPolicy = BEFORE_CUT_OVER,
  ): Promise<VerifierIdentity<ID>> {
    if (!isPrincipalDID(did)) {
      return Promise.reject(
        new RangeError(
          `${did} names no principal: it is not an ML-DSA-65 ` +
            "identifier or a canonical Ed25519 did:key.",
        ),
      );
    }
    return Promise.resolve(new VerifierIdentity(did, policy));
  }
}
