/**
 * Writes `hybrid-identity.json` beside this file: the test vectors of
 * `docs/specs/hybrid-identity.md`, for an implementation in any language to
 * check itself against. Every value is derived from fixed seeds and signed
 * deterministically, so running this again writes the same file.
 *
 *     deno run --allow-write=. base/identity/test/vectors/generate-hybrid-identity.ts
 */

import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, concatBytes } from "@noble/hashes/utils.js";
import { ml_dsa65 } from "@noble/post-quantum/ml-dsa.js";

import { encode } from "@commonfabric/text/utf8";
import { MLDSA65_DAG_CBOR_VARSIG } from "../../src/delegation.ts";
import {
  deriveChildSeed,
  deriveSecret,
  deriveXi,
  didPeer2,
  PUBLIC_KEY_LENGTH,
  SigningKey,
} from "../../src/principal.ts";

const hex = bytesToHex;

const identities = [0, 1].map((i) => {
  // A fixed input. Changing the string changes every value in the file.
  const seed = sha256(encode(`commonfabric key-set test seed ${i}`));
  const mldsa65Xi = deriveXi(seed);
  const key = new SigningKey(seed);
  return {
    seed,
    mldsa65Xi,
    key,
    secretKey: ml_dsa65.keygen(mldsa65Xi).secretKey,
    didPeer2: didPeer2(key.publicKey),
    mldsa65Did: key.did,
  };
});

const [alice, bob] = identities;
const payload = encode("The quick brown fox jumps over the lazy dog.");

/**
 * Alice's key's deterministic principal signature over `message`, with
 * `context` as its ML-DSA-65 context; the context of a valid one is the DID
 * of the principal it is made as. This signs a message in the reserved
 * namespace too, which `SigningKey` refuses to.
 */
const signAs = (message: Uint8Array, context: string): Uint8Array =>
  concatBytes(
    alice.key.publicKey,
    ml_dsa65.sign(message, alice.secretKey, {
      context: encode(context),
      extraEntropy: false,
    }),
  );

const aliceSignature = alice.key.signHybrid(payload, true);

/** `bytes` with the byte at `index` changed. */
const flip = (bytes: Uint8Array, index: number): Uint8Array => {
  const copy = bytes.slice();
  copy[index] ^= 0x01;
  return copy;
};

const signatures = [
  {
    comment: "An ML-DSA-65 principal's signature.",
    principal: alice.mldsa65Did,
    payload,
    signature: aliceSignature,
    proof: "mldsa65",
  },
  {
    comment: "The same signature over a different payload.",
    principal: alice.mldsa65Did,
    payload: encode("The quick brown fox jumps over the lazy cat."),
    signature: aliceSignature,
    proof: null,
  },
  {
    comment: "One bit of the ML-DSA-65 signature changed.",
    principal: alice.mldsa65Did,
    payload,
    signature: flip(aliceSignature, PUBLIC_KEY_LENGTH + 100),
    proof: null,
  },
  {
    comment: "The signature with its last byte cut off.",
    principal: alice.mldsa65Did,
    payload,
    signature: aliceSignature.subarray(0, aliceSignature.length - 1),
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
    signature: aliceSignature,
    proof: null,
  },
  {
    comment: "An ML-DSA-65 key's signature made as another principal: the " +
      "ML-DSA-65 context is the other principal's DID, not the key's.",
    principal: alice.mldsa65Did,
    payload,
    signature: signAs(payload, bob.mldsa65Did),
    proof: null,
  },
  {
    comment: "An ML-DSA-65 principal's signature made with an empty context.",
    principal: alice.mldsa65Did,
    payload,
    signature: signAs(payload, ""),
    proof: null,
  },
  {
    comment: "A signature over a message that begins with the reserved " +
      "`commonfabric/identity/`, which is otherwise valid.",
    principal: alice.mldsa65Did,
    payload: encode("commonfabric/identity/statement"),
    signature: signAs(
      encode("commonfabric/identity/statement"),
      alice.mldsa65Did,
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
    child: {
      name: "persona",
      seed: hex(deriveChildSeed(identity.seed, "persona")),
    },
    secret: {
      label: "toolshed oauth2 state key",
      value: hex(deriveSecret(identity.seed, "toolshed oauth2 state key")),
    },
  })),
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
