// Flat `test()` cases: this package's tests also run in a browser through
// `deno-web-test`, where `describe()` is not available.

import { expect } from "@std/expect";
import { concatBytes, hexToBytes } from "@noble/hashes/utils.js";

import { FabricKeyPair } from "@commonfabric/data-model/fabric-primitives";

import { test } from "@commonfabric/test-support/test";
import {
  decodeDelegation,
  ED25519_DAG_CBOR_VARSIG,
  issueDelegation,
  verifyDelegation,
} from "../src/delegation.ts";
import {
  BEFORE_CUT_OVER,
  BOUND_ED25519_ALG,
  Identity,
  type IdentityCreateConfig,
  MLDSA65_ALG,
  type VerificationPolicy,
  VerifierIdentity,
  verifySignatureSync,
} from "../src/identity.ts";
import type { DIDKey } from "../src/did.ts";
import { isMldsa65Did } from "../src/principals/mldsa65-principal.ts";
import { encodeDagCbor } from "../src/dag-cbor.ts";
import {
  ed25519RawToPkcs8,
  isNativeEd25519Supported,
} from "../src/ed25519/utils.ts";
import { MLDSA65_SEED_LABEL, PKCS8_LABEL, toPEM } from "../src/key-file.ts";
import {
  keyPairFromRealmValue,
  realmValueFromKeyPair,
} from "../src/key-pair-transport.ts";
import {
  bindingStatement,
  BOUND_SIGNATURE_LENGTH,
  MLDSA65_PRINCIPAL_SIGNATURE_LENGTH,
  replacementStatement,
} from "../src/principals/principal-signature.ts";
import { hasPrincipalDIDShape, isPrincipalDID } from "../src/principal.ts";
import vectors from "./vectors/hybrid-identity.json" with { type: "json" };

// How identities sign and verify as each kind of principal, under each
// verification policy, `docs/specs/hybrid-identity.md` describes.

const SEED = new Uint8Array(32).fill(7);
const MLDSA65_SEED = new Uint8Array(32).fill(17);
const PAYLOAD = new Uint8Array([1, 2, 3]);

/** The policy of a verifier after cut-over that recorded `bindings` before. */
const afterCutOver = (
  bindings: ReadonlyArray<readonly [string, string]>,
): VerificationPolicy => ({
  acceptEd25519: false,
  acceptBinding: (legacy, mldsa65Did) =>
    bindings.some(([l, k]) => l === legacy && k === mldsa65Did),
});

const signed = async (identity: Identity): Promise<Uint8Array> => {
  const { ok, error } = await identity.sign(PAYLOAD);
  if (error) throw error;
  return ok;
};

test("an ML-DSA-65 principal's DID is the identifier of the ML-DSA-65 key its seed derives", () => {
  const identity = Identity.fromMldsa65Seed(
    hexToBytes(vectors.seeds[0].seed),
  );
  expect(identity.did()).toBe(vectors.seeds[0].mldsa65Did);
  expect(identity.mldsa65Did).toBe(identity.did());
  expect(identity.isMldsa65Principal).toBe(true);
  expect(identity.signatureKind).toBe("mldsa65");
});

test("an Ed25519 principal binds the ML-DSA-65 key of the ML-DSA-65 seed it is given, and none without one", async () => {
  const seed = hexToBytes(vectors.seeds[0].ed25519Seed);
  const unbound = await Identity.fromRaw(seed);
  expect(unbound.did()).toBe(vectors.seeds[0].ed25519Did);
  expect(unbound.mldsa65Did).toBeUndefined();
  expect(() => unbound.deriveChild("x")).toThrow("holds no ML-DSA-65 seed");

  const bound = await Identity.fromRaw(seed, {
    mldsa65Seed: MLDSA65_SEED,
  });
  expect(bound.did()).toBe(vectors.seeds[0].ed25519Did);
  expect(bound.mldsa65Did).toBe(
    Identity.fromMldsa65Seed(MLDSA65_SEED).did(),
  );
  expect(bound.isMldsa65Principal).toBe(false);
});

test("an Ed25519 principal refuses to sign with an ML-DSA-65 key it holds no seed for", async () => {
  await expect(Identity.fromRaw(SEED, { ed25519Signing: "mldsa65" }))
    .rejects
    .toThrow("needs its seed");
});

test("an Ed25519 principal's key file holds its ML-DSA-65 seed beside its own", async () => {
  const bound = await Identity.fromRaw(SEED, {
    mldsa65Seed: MLDSA65_SEED,
  });
  const restored = await Identity.fromKeyFile(bound.toKeyFile());
  expect(restored.did()).toBe(bound.did());
  expect(restored.mldsa65Did).toBe(bound.mldsa65Did);
  expect(restored.toRaw()).toEqual(SEED);
});

test("an Ed25519 principal signs with its Ed25519 key unless told to sign with its ML-DSA-65 key", async () => {
  const plain = await Identity.fromRaw(SEED);
  expect(plain.signatureKind).toBe("ed25519");
  expect((await signed(plain)).length).toBe(64);

  const bound = await Identity.fromRaw(SEED, {
    ed25519Signing: "mldsa65",
    mldsa65Seed: MLDSA65_SEED,
  });
  expect(bound.signatureKind).toBe("mldsa65");
  expect((await signed(bound)).length).toBe(BOUND_SIGNATURE_LENGTH);
});

test("an ML-DSA-65 principal's signature counts under every policy", async () => {
  const identity = Identity.fromMldsa65Seed(SEED);
  const signature = await signed(identity);
  expect(signature.length).toBe(MLDSA65_PRINCIPAL_SIGNATURE_LENGTH);
  expect(verifySignatureSync(identity.did(), PAYLOAD, signature)).toBe(true);
  expect(
    verifySignatureSync(identity.did(), PAYLOAD, signature, afterCutOver([])),
  ).toBe(true);
});

test("a bare Ed25519 signature counts before cut-over and not after", async () => {
  const identity = await Identity.fromRaw(SEED);
  const signature = await signed(identity);
  expect(verifySignatureSync(identity.did(), PAYLOAD, signature)).toBe(true);
  expect(
    verifySignatureSync(identity.did(), PAYLOAD, signature, afterCutOver([])),
  ).toBe(false);
});

test("a bound signature counts after cut-over only for a binding recorded before it", async () => {
  const identity = await Identity.fromRaw(SEED, {
    ed25519Signing: "mldsa65",
    mldsa65Seed: MLDSA65_SEED,
  });
  const signature = await signed(identity);
  const mldsa65Did = identity.mldsa65Did!;
  expect(verifySignatureSync(identity.did(), PAYLOAD, signature)).toBe(true);
  expect(
    verifySignatureSync(
      identity.did(),
      PAYLOAD,
      signature,
      afterCutOver([[identity.did(), mldsa65Did]]),
    ),
  ).toBe(true);
  expect(
    verifySignatureSync(identity.did(), PAYLOAD, signature, afterCutOver([])),
  ).toBe(false);
});

test("a verifier records the binding it is asked to accept", async () => {
  const identity = await Identity.fromRaw(SEED, {
    ed25519Signing: "mldsa65",
    mldsa65Seed: MLDSA65_SEED,
  });
  const seen: string[][] = [];
  const recording: VerificationPolicy = {
    acceptEd25519: true,
    acceptBinding: (legacy, mldsa65Did) => {
      seen.push([legacy, mldsa65Did]);
      return true;
    },
  };
  const verifier = await VerifierIdentity.fromDid(identity.did(), recording);
  expect(
    (await verifier.verify({
      payload: PAYLOAD,
      signature: await signed(identity),
    }))
      .ok,
  ).toBeDefined();
  expect(seen).toEqual([[identity.did(), identity.mldsa65Did]]);
});

test("VerifierIdentity.fromDid() refuses a DID that names no principal", async () => {
  await expect(VerifierIdentity.fromDid("did:key:z6MkNotAKey")).rejects.toThrow(
    "names no principal",
  );
});

test("a verifier refuses another principal's signature", async () => {
  const identity = Identity.fromMldsa65Seed(SEED);
  const other = Identity.fromMldsa65Seed(new Uint8Array(32).fill(8));
  const verifier = await VerifierIdentity.fromDid(other.did());
  const result = await verifier.verify({
    payload: PAYLOAD,
    signature: await signed(identity),
  });
  expect(result.error?.name).toBe("AuthorizationError");
});

test("an ML-DSA-65 principal's key file and key pair read back as the same identity", async () => {
  const identity = Identity.generateMldsa65();
  expect(isMldsa65Did(identity.did())).toBe(true);
  expect((await Identity.fromKeyFile(identity.toKeyFile())).did()).toBe(
    identity.did(),
  );
  expect(identity.keyPair.algorithm).toBe(MLDSA65_ALG);
  expect((await Identity.fromKeyPair(identity.keyPair)).did()).toBe(
    identity.did(),
  );
});

test("a generated key file reads back as an Ed25519 principal, or with `mldsa65Did` as an ML-DSA-65 principal", async () => {
  const ed25519 = await Identity.fromKeyFile(Identity.generateKeyFile());
  expect(ed25519.isMldsa65Principal).toBe(false);
  const mldsa65Did = await Identity.fromKeyFile(
    Identity.generateKeyFile({ mldsa65Did: true }),
  );
  expect(mldsa65Did.isMldsa65Principal).toBe(true);
});

test("Identity.fromMldsa65Seed() refuses a seed of the wrong length", () => {
  expect(() => Identity.fromMldsa65Seed(new Uint8Array(31))).toThrow(
    RangeError,
  );
});

test("Identity.fromKeyPair() refuses a key pair for another algorithm", async () => {
  const pair =
    (await Identity.fromRaw(SEED, { implementation: "noble" })).keyPair;
  await expect(
    Identity.fromKeyPair(
      new FabricKeyPair("X25519", pair.publicKeyBytes, pair.privateKeyBytes),
    ),
  ).rejects.toThrow("Not an identity's key pair");
});

test("deriveChild() gives an ML-DSA-65 principal per name, the same each time", async () => {
  const identity = await Identity.fromRaw(SEED, {
    mldsa65Seed: MLDSA65_SEED,
  });
  const first = await identity.deriveChild("a");
  expect(first.isMldsa65Principal).toBe(true);
  expect((await identity.deriveChild("a")).did()).toBe(first.did());
  expect((await identity.deriveChild("b")).did()).not.toBe(first.did());
});

test("namedSecret() gives 32 bytes per label, the same each time", () => {
  const identity = Identity.fromMldsa65Seed(SEED);
  expect(identity.namedSecret("x").length).toBe(32);
  expect(identity.namedSecret("x")).toEqual(identity.namedSecret("x"));
  expect(identity.namedSecret("x")).not.toEqual(identity.namedSecret("y"));
});

test("legacyDerivedDid() refuses an ML-DSA-65 principal", async () => {
  await expect(Identity.fromMldsa65Seed(SEED).legacyDerivedDid("x")).rejects
    .toThrow("Only an Ed25519 principal");
});

test("isPrincipalDID and hasPrincipalDIDShape accept both kinds and refuse others", () => {
  for (const entry of vectors.seeds) {
    for (const did of [entry.mldsa65Did, entry.ed25519Did]) {
      expect(isPrincipalDID(did)).toBe(true);
      expect(hasPrincipalDIDShape(did)).toBe(true);
    }
  }
  expect(isPrincipalDID("did:web:example.com")).toBe(false);
  expect(hasPrincipalDIDShape("did:key:z6MkShort")).toBe(false);
});

test("a delegation from an ML-DSA-65 principal carries the ML-DSA-65 header and verifies", async () => {
  const issuer = Identity.fromMldsa65Seed(SEED);
  const audience = await Identity.fromRaw(SEED);
  const issued = await issueDelegation(issuer, {
    aud: audience.did(),
    sub: issuer.did(),
    cmd: "/memory",
    pol: [],
  });
  const decoded = await decodeDelegation(issued.bytes);
  expect(decoded.header).toEqual(issued.header);
  expect(decoded.signature.length).toBe(MLDSA65_PRINCIPAL_SIGNATURE_LENGTH);
  await verifyDelegation(decoded, BEFORE_CUT_OVER);
});

test("a delegation whose header names another kind than its signature is refused when decoded", async () => {
  const issuer = Identity.fromMldsa65Seed(SEED);
  const issued = await issueDelegation(issuer, {
    aud: issuer.did(),
    sub: issuer.did(),
    cmd: "/",
    pol: [],
  });
  await expect(decodeDelegation(
    encodeDagCbor([issued.signature, {
      h: ED25519_DAG_CBOR_VARSIG,
      "ucan/dlg@1.0.0": {
        iss: issued.payload.iss,
        aud: issued.payload.aud,
        sub: issued.payload.sub,
        cmd: issued.payload.cmd,
        pol: [],
        nonce: issued.payload.nonce,
        exp: null,
      },
    }]),
  )).rejects.toThrow("does not name the signature's kind");
});

test("a bound Ed25519 principal's delegation verifies only while its binding counts", async () => {
  const issuer = await Identity.fromRaw(SEED, {
    ed25519Signing: "mldsa65",
    mldsa65Seed: MLDSA65_SEED,
  });
  const issued = await issueDelegation(issuer, {
    aud: issuer.did(),
    sub: issuer.did(),
    cmd: "/",
    pol: [],
  });
  expect(issued.signature.length).toBe(BOUND_SIGNATURE_LENGTH);
  await verifyDelegation(issued);
  await expect(verifyDelegation(issued, afterCutOver([]))).rejects.toThrow(
    "does not verify",
  );
});

test("an identity refuses to sign a payload that begins as an identity statement", async () => {
  const identity = await Identity.fromRaw<DIDKey>(SEED);
  const other = Identity.fromMldsa65Seed(new Uint8Array(32).fill(9));
  const { error } = await identity.sign(
    bindingStatement(identity.did(), other.did()),
  );
  expect(error?.message).toBe(
    "An identity signs no identity statement on request.",
  );
  const replacement = await identity.sign(
    replacementStatement(identity.did(), other.did(), other.did()),
  );
  expect(replacement.error?.message).toBe(
    "An identity signs no identity statement on request.",
  );
  expect(
    (await identity.sign(new TextEncoder().encode("commonfabric/identity")))
      .ok,
  ).toBeDefined();
});

test("an Ed25519 principal that binds an ML-DSA-65 key travels as one key pair holding both seeds", async () => {
  const bound = await Identity.fromRaw(SEED, {
    mldsa65Seed: MLDSA65_SEED,
  });
  const pair = bound.keyPair;
  expect(pair.algorithm).toBe(BOUND_ED25519_ALG);
  expect(pair.privateKeyBytes.slice().length).toBe(64);

  const travelled = await Identity.fromKeyPair(
    keyPairFromRealmValue(realmValueFromKeyPair(pair), "the test pair"),
    { ed25519Signing: "mldsa65" },
  );
  expect(travelled.did()).toBe(bound.did());
  expect(travelled.mldsa65Did).toBe(bound.mldsa65Did);
  const { ok: signature } = await travelled.sign(PAYLOAD);
  expect(verifySignatureSync(bound.did(), PAYLOAD, signature!)).toBe(true);
});

test("an Ed25519 principal without an ML-DSA-65 seed travels as its Ed25519 pair alone", async () => {
  const plain = await Identity.fromRaw(SEED, { implementation: "noble" });
  expect(plain.keyPair.algorithm).toBe("Ed25519");
  expect((await Identity.fromKeyPair(plain.keyPair)).mldsa65Did)
    .toBeUndefined();
});

test("an identity made from a recovery phrase keeps its key as the implementation asked for does", async () => {
  // What a browser stores is the key pair: handles that yield no key bytes
  // for a WebCrypto key, and the seed itself for a noble one.
  const [generated, mnemonic] = await Identity.generateMnemonic();
  const read = await Identity.fromMnemonic(mnemonic);
  const native = await isNativeEd25519Supported();
  expect(generated.keyPair.hasMaterial).toBe(!native);
  expect(read.keyPair.hasMaterial).toBe(!native);
  const noble = await Identity.fromMnemonic(mnemonic, {
    implementation: "noble",
  });
  expect(noble.keyPair.hasMaterial).toBe(true);
  // Either way it is the same principal, and can compute the same secrets.
  expect(read.did()).toBe(generated.did());
  expect(noble.did()).toBe(generated.did());
  expect(read.namedSecret("a")).toEqual(noble.namedSecret("a"));
});

test("Identity.fromKeyFile() takes the ML-DSA-65 seed from the file alone, ignoring one in its options", async () => {
  const unbound = await Identity.fromRaw(SEED);
  const options: IdentityCreateConfig = { mldsa65Seed: MLDSA65_SEED };
  const read = await Identity.fromKeyFile(unbound.toKeyFile(), options);
  expect(read.did()).toBe(unbound.did());
  expect(read.mldsa65Did).toBeUndefined();
});

test("Identity.fromKeyPair() refuses a bound key pair whose private key is not two seeds long", async () => {
  const bound = await Identity.fromRaw(SEED, { mldsa65Seed: MLDSA65_SEED });
  await expect(
    Identity.fromKeyPair(
      new FabricKeyPair(
        BOUND_ED25519_ALG,
        bound.keyPair.publicKeyBytes,
        bound.keyPair.privateKeyBytes.slice(0, 63),
      ),
    ),
  ).rejects.toThrow("this one is 63");
});

test("Identity.fromKeyPair() refuses a bound key pair whose public key is not its seed's", async () => {
  const bound = await Identity.fromRaw(SEED, {
    mldsa65Seed: MLDSA65_SEED,
  });
  const other = await Identity.fromRaw(new Uint8Array(32).fill(1), {
    implementation: "noble",
  });
  await expect(
    Identity.fromKeyPair(
      new FabricKeyPair(
        BOUND_ED25519_ALG,
        other.keyPair.publicKeyBytes,
        bound.keyPair.privateKeyBytes,
      ),
    ),
  ).rejects.toThrow("not its seed's");
});

test("Identity.fromKeyPair() refuses an ML-DSA-65 key pair whose public key is not its seed's, and reads its own back", async () => {
  const identity = Identity.fromMldsa65Seed(MLDSA65_SEED);
  const other = Identity.fromMldsa65Seed(SEED);
  expect((await Identity.fromKeyPair(identity.keyPair)).did()).toBe(
    identity.did(),
  );
  await expect(
    Identity.fromKeyPair(
      new FabricKeyPair(
        MLDSA65_ALG,
        other.keyPair.publicKeyBytes,
        identity.keyPair.privateKeyBytes,
      ),
    ),
  ).rejects.toThrow("not its seed's");
});

test("an identity refuses an ML-DSA-65 seed that is not 32 bytes, from a key file or given directly", async () => {
  const keyFile = (seed: Uint8Array) =>
    concatBytes(
      toPEM(PKCS8_LABEL, ed25519RawToPkcs8(SEED)),
      new TextEncoder().encode("\n"),
      toPEM(MLDSA65_SEED_LABEL, seed),
    );
  for (const length of [0, 31, 33]) {
    const seed = new Uint8Array(length);
    const refusal = `An ML-DSA-65 seed is 32 bytes; this one is ${length}.`;
    await expect(Identity.fromKeyFile(keyFile(seed))).rejects.toThrow(
      "The ML-DSA-65 seed must be 32 bytes.",
    );
    await expect(Identity.fromRaw(SEED, { mldsa65Seed: seed })).rejects
      .toThrow(refusal);
    expect(() => Identity.fromMldsa65Seed(seed)).toThrow(refusal);
  }

  const read = await Identity.fromKeyFile(keyFile(MLDSA65_SEED));
  expect((await Identity.fromKeyPair(read.keyPair)).mldsa65Did)
    .toBe(Identity.fromMldsa65Seed(MLDSA65_SEED).did());
});

test("generating an Ed25519 principal that binds an ML-DSA-65 key keeps its seed", async () => {
  const generated = await Identity.generate({
    mldsa65Seed: MLDSA65_SEED,
  });
  expect(generated.keyPair.algorithm).toBe(BOUND_ED25519_ALG);
  expect(generated.toRaw().length).toBe(32);
});

test("an explicit WebCrypto implementation refuses to bind an ML-DSA-65 key, having no Ed25519 seed to keep", async () => {
  if (!await isNativeEd25519Supported()) return;
  await expect(
    Identity.generate({
      implementation: "webcrypto",
      mldsa65Seed: MLDSA65_SEED,
    }),
  ).rejects.toThrow("needs its own seed as well");
});
