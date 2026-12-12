/**
 * Writes `hybrid-identity.json` beside this file: the test vectors of
 * `docs/specs/hybrid-identity.md`, for an implementation in any language to
 * check itself against. Every value is derived from fixed seeds and signed
 * deterministically, so running this again writes the same file.
 *
 *     deno run --allow-write=. base/identity/test/vectors/generate-hybrid-identity.ts
 */

import { ed25519 } from "@noble/curves/ed25519.js";
import { bytesToNumberLE, numberToBytesLE } from "@noble/curves/utils.js";
import { sha256, sha512 } from "@noble/hashes/sha2.js";
import { bytesToHex, concatBytes, hexToBytes } from "@noble/hashes/utils.js";
import { base58btc } from "multiformats/bases/base58";

import { encode } from "@commonfabric/text/utf8";
import {
  childSeed,
  didOfMldsa65Key,
  MLDSA65_PUB_CODE,
  mldsa65XiFromSeed,
  namedSecret,
  varintBytes,
} from "../../src/principals/mldsa65-principal.ts";
import { Mldsa65SigningKey } from "../../src/principals/mldsa65.ts";
import {
  bindingStatement,
  replacementStatement,
  signAsPrincipal,
} from "../../src/principals/principal-signature.ts";
import { MLDSA65_DAG_CBOR_VARSIG } from "../../src/delegation.ts";
import { bytesToDid } from "../../src/ed25519/utils.ts";

const hex = bytesToHex;

const identities = [0, 1].map((i) => {
  // Fixed inputs. Changing either string changes every value in the file.
  const seed = sha256(encode(`commonfabric key-set test seed ${i}`));
  const ed25519Seed = sha256(encode(`commonfabric Ed25519 test seed ${i}`));
  const mldsa65Xi = mldsa65XiFromSeed(seed);
  const key = new Mldsa65SigningKey(mldsa65Xi);
  return {
    seed,
    mldsa65Xi,
    key,
    didPeer2: `did:peer:2.V${
      base58btc.encode(
        concatBytes(varintBytes(MLDSA65_PUB_CODE), key.publicKey),
      )
    }`,
    mldsa65Did: didOfMldsa65Key(key.publicKey),
    ed25519Seed,
    ed25519: bytesToDid(ed25519.getPublicKey(ed25519Seed)),
  };
});

const [alice, bob] = identities;
const payload = encode("The quick brown fox jumps over the lazy dog.");
const deterministic = { deterministic: true };

const aliceAsMldsa65 = signAsPrincipal(
  alice.key,
  alice.mldsa65Did,
  payload,
  deterministic,
);
const aliceAsLegacy = signAsPrincipal(
  alice.key,
  alice.ed25519,
  payload,
  deterministic,
);
const aliceBinding = ed25519.sign(
  bindingStatement(alice.ed25519, alice.mldsa65Did),
  alice.ed25519Seed,
);
const bobBindingToAlice = ed25519.sign(
  bindingStatement(bob.ed25519, alice.mldsa65Did),
  bob.ed25519Seed,
);

/**
 * An Ed25519 signature by `seed` over `message` whose commitment is
 * `rPoint`, with `rScalar` the part of it the signer knows the discrete
 * logarithm of: `S = rScalar + k * a`. A commitment carrying anything else,
 * the identity or a torsion point, makes a signature only some verification
 * equations accept.
 */
const craftedEd25519 = (
  seed: Uint8Array,
  message: Uint8Array,
  rPoint: InstanceType<typeof ed25519.Point>,
  rScalar: bigint,
): Uint8Array => {
  const { scalar, pointBytes } = ed25519.utils.getExtendedPublicKey(seed);
  const order = ed25519.Point.Fn.ORDER;
  const r = rPoint.toBytes();
  const k = bytesToNumberLE(
    sha512.create().update(r).update(pointBytes).update(message).digest(),
  ) % order;
  return concat(r, numberToBytesLE((rScalar + k * scalar) % order, 32));
};

/** A point of order eight. */
const TORSION_POINT = ed25519.Point.fromBytes(
  hexToBytes(
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
  ),
);

/** `bytes` with the byte at `index` changed. */
const flip = (bytes: Uint8Array, index: number): Uint8Array => {
  const copy = bytes.slice();
  copy[index] ^= 0x01;
  return copy;
};

const concat = (...parts: Uint8Array[]): Uint8Array => {
  const result = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
};

/** `signature`, a bare Ed25519 signature, with the group order added to S. */
const malleated = (signature: Uint8Array): Uint8Array =>
  concat(
    signature.subarray(0, 32),
    numberToBytesLE(
      bytesToNumberLE(signature.subarray(32)) + ed25519.Point.Fn.ORDER,
      32,
    ),
  );

const MLDSA_SIGNATURE_START = 1952;

const signatures = [
  {
    comment: "An ML-DSA-65 principal's signature.",
    principal: alice.mldsa65Did,
    payload,
    signature: aliceAsMldsa65,
    proof: "mldsa65",
  },
  {
    comment: "The same signature over a different payload.",
    principal: alice.mldsa65Did,
    payload: encode("The quick brown fox jumps over the lazy cat."),
    signature: aliceAsMldsa65,
    proof: null,
  },
  {
    comment: "One bit of the ML-DSA-65 signature changed.",
    principal: alice.mldsa65Did,
    payload,
    signature: flip(aliceAsMldsa65, MLDSA_SIGNATURE_START + 100),
    proof: null,
  },
  {
    comment: "The signature with its last byte cut off.",
    principal: alice.mldsa65Did,
    payload,
    signature: aliceAsMldsa65.subarray(0, aliceAsMldsa65.length - 1),
    proof: null,
  },
  {
    comment: "The ML-DSA-65 key alone, with no ML-DSA-65 signature.",
    principal: alice.mldsa65Did,
    payload,
    signature: alice.key.publicKey,
    proof: null,
  },
  {
    comment:
      "A valid signature by an ML-DSA-65 key the principal does not name.",
    principal: bob.mldsa65Did,
    payload,
    signature: aliceAsMldsa65,
    proof: null,
  },
  {
    comment: "An ML-DSA-65 key's signature made as another principal: the " +
      "ML-DSA-65 context is the Ed25519 principal, not the ML-DSA-65 key.",
    principal: alice.mldsa65Did,
    payload,
    signature: aliceAsLegacy,
    proof: null,
  },
  {
    comment: "A bare Ed25519 signature by an Ed25519 principal.",
    principal: alice.ed25519,
    payload,
    signature: ed25519.sign(payload, alice.ed25519Seed),
    proof: "ed25519",
  },
  {
    comment: "A bare Ed25519 signature with the group order L added to its " +
      "scalar S, which then is not below L.",
    principal: alice.ed25519,
    payload,
    signature: malleated(ed25519.sign(payload, alice.ed25519Seed)),
    proof: null,
  },
  {
    comment: "A bare Ed25519 signature whose commitment R is the identity " +
      "point, which is of small order. It satisfies the equation without " +
      "the cofactor, and is refused for R's order.",
    principal: alice.ed25519,
    payload,
    signature: craftedEd25519(
      alice.ed25519Seed,
      payload,
      ed25519.Point.ZERO,
      0n,
    ),
    proof: null,
  },
  {
    comment: "A bare Ed25519 signature whose commitment R carries a torsion " +
      "component. Only the equation with the cofactor accepts it, so it is " +
      "refused.",
    principal: alice.ed25519,
    payload,
    signature: craftedEd25519(
      alice.ed25519Seed,
      payload,
      ed25519.Point.BASE.multiply(12345n).add(TORSION_POINT),
      12345n,
    ),
    proof: null,
  },
  {
    comment: "A bound Ed25519 principal's signature.",
    principal: alice.ed25519,
    payload,
    signature: concat(aliceAsLegacy, aliceBinding),
    proof: "bound",
    mldsa65Did: alice.mldsa65Did,
  },
  {
    comment: "A bound signature whose binding statement names another " +
      "Ed25519 principal.",
    principal: alice.ed25519,
    payload,
    signature: concat(aliceAsLegacy, bobBindingToAlice),
    proof: null,
  },
  {
    comment: "Another principal's binding to the same ML-DSA-65 key, with an " +
      "ML-DSA-65 signature made as the first principal.",
    principal: bob.ed25519,
    payload,
    signature: concat(aliceAsLegacy, bobBindingToAlice),
    proof: null,
  },
  {
    comment: "A bound signature with the binding statement's signature " +
      "left off.",
    principal: alice.ed25519,
    payload,
    signature: aliceAsLegacy,
    proof: null,
  },
  {
    comment: "An ML-DSA-65 principal's signature made with an empty context.",
    principal: alice.mldsa65Did,
    payload,
    signature: concat(
      alice.key.publicKey,
      alice.key.sign(payload, new Uint8Array(), deterministic),
    ),
    proof: null,
  },
];

const vectors = {
  specification: "docs/specs/hybrid-identity.md",
  encoding: "Every byte string is lowercase hexadecimal. A payload, seed, " +
    "or signature is bytes; a DID, name, or label is a string.",
  seeds: identities.map((identity) => ({
    seed: hex(identity.seed),
    mldsa65Xi: hex(identity.mldsa65Xi),
    publicKey: hex(identity.key.publicKey),
    didPeer2: identity.didPeer2,
    mldsa65Did: identity.mldsa65Did,
    ed25519Seed: hex(identity.ed25519Seed),
    ed25519Did: identity.ed25519,
    child: { name: "persona", seed: hex(childSeed(identity.seed, "persona")) },
    secret: {
      label: "toolshed oauth2 state key",
      value: hex(namedSecret(identity.seed, "toolshed oauth2 state key")),
    },
  })),
  bindingStatements: [{
    legacy: alice.ed25519,
    mldsa65Did: alice.mldsa65Did,
    bytes: hex(bindingStatement(alice.ed25519, alice.mldsa65Did)),
    signature: hex(aliceBinding),
  }],
  replacementStatements: [{
    legacy: alice.ed25519,
    oldMldsa65Did: alice.mldsa65Did,
    newMldsa65Did: bob.mldsa65Did,
    bytes: hex(
      replacementStatement(
        alice.ed25519,
        alice.mldsa65Did,
        bob.mldsa65Did,
      ),
    ),
    signature: hex(
      ed25519.sign(
        replacementStatement(
          alice.ed25519,
          alice.mldsa65Did,
          bob.mldsa65Did,
        ),
        alice.ed25519Seed,
      ),
    ),
  }],
  signatures: signatures.map(({ signature, payload, ...rest }) => ({
    ...rest,
    payload: hex(payload),
    signature: hex(signature),
  })),
  ucanVarsigHeader: hex(MLDSA65_DAG_CBOR_VARSIG),
  cf1ProofKind: "mldsa65",
};

await Deno.writeTextFile(
  new URL("./hybrid-identity.json", import.meta.url),
  JSON.stringify(vectors, null, 2) + "\n",
);
