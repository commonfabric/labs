import { expect } from "@std/expect";
import { ed25519 } from "@noble/curves/ed25519.js";
import { hexToBytes } from "@noble/hashes/utils.js";

import { test } from "@commonfabric/test-support/test";
import type { DIDKey, PrincipalDID } from "../src/did.ts";
import {
  childSeed,
  didOfMldsa65Key,
  isMldsa65Did,
  mldsa65XiFromSeed,
  namedSecret,
} from "../src/principals/mldsa65-principal.ts";
import { Mldsa65SigningKey, verifyMldsa65 } from "../src/principals/mldsa65.ts";
import {
  bindingStatement,
  replacementStatement,
  signAsPrincipal,
  verifyPrincipalSignature,
} from "../src/principals/principal-signature.ts";
import { MLDSA65_DAG_CBOR_VARSIG } from "../src/delegation.ts";
import { Identity } from "../src/identity.ts";
import vectors from "./vectors/hybrid-identity.json" with { type: "json" };

// These tests check the implementation against the vectors other languages
// check theirs against, `vectors/hybrid-identity.json`.

const hex = hexToBytes;

const key = new Mldsa65SigningKey(hex(vectors.seeds[0].mldsa65Xi));
const message = new Uint8Array([1, 2, 3]);
const context = new Uint8Array([4]);

test("an ML-DSA-65 signature verifies under its context, and not another", () => {
  const signature = key.sign(message, context);
  expect(verifyMldsa65(key.publicKey, message, signature, context)).toBe(true);
  expect(verifyMldsa65(key.publicKey, message, signature, new Uint8Array()))
    .toBe(false);
  expect(
    verifyMldsa65(key.publicKey, new Uint8Array([1, 2]), signature, context),
  ).toBe(false);
});

test("a deterministic ML-DSA-65 signature repeats, and a hedged one does not", () => {
  const deterministic = { deterministic: true };
  expect(key.sign(message, context, deterministic)).toEqual(
    key.sign(message, context, deterministic),
  );
  expect(key.sign(message, context)).not.toEqual(key.sign(message, context));
});

test("ML-DSA-65 verification refuses input of the wrong length", () => {
  const signature = key.sign(message, context);
  const publicKey = key.publicKey;
  expect(verifyMldsa65(publicKey.subarray(1), message, signature, context))
    .toBe(false);
  expect(verifyMldsa65(publicKey, message, signature.subarray(1), context))
    .toBe(false);
  expect(verifyMldsa65(publicKey, message, signature, new Uint8Array(256)))
    .toBe(false);
});

test("ML-DSA-65 signing takes a 255-byte context and refuses a longer one", () => {
  const longest = new Uint8Array(255);
  expect(
    verifyMldsa65(key.publicKey, message, key.sign(message, longest), longest),
  ).toBe(true);
  expect(() => key.sign(message, new Uint8Array(256))).toThrow(RangeError);
});

test("an ML-DSA-65 signing key refuses a seed of the wrong length", () => {
  expect(() => new Mldsa65SigningKey(new Uint8Array(31))).toThrow(RangeError);
});

test("each seed derives the keys, identifiers and secrets the vectors give", async () => {
  for (const entry of vectors.seeds) {
    const seed = hex(entry.seed);
    const mldsa65Xi = mldsa65XiFromSeed(seed);
    expect(mldsa65Xi).toEqual(hex(entry.mldsa65Xi));
    const publicKey = new Mldsa65SigningKey(mldsa65Xi).publicKey;
    expect(publicKey).toEqual(hex(entry.publicKey));
    expect(didOfMldsa65Key(publicKey)).toBe(entry.mldsa65Did);
    expect(Identity.fromMldsa65Seed(seed).did()).toBe(entry.mldsa65Did);
    expect(childSeed(seed, entry.child.name)).toEqual(hex(entry.child.seed));
    expect(namedSecret(seed, entry.secret.label)).toEqual(
      hex(entry.secret.value),
    );
    expect(
      (await Identity.fromRaw(hex(entry.ed25519Seed), {
        implementation: "noble",
      })).did(),
    ).toBe(entry.ed25519Did);
  }
});

test("derivation refuses a seed of the wrong length", () => {
  expect(() => mldsa65XiFromSeed(new Uint8Array(31))).toThrow(RangeError);
});

test("derivation refuses a name or label holding a lone surrogate, which UTF-8 cannot carry", () => {
  const seed = hex(vectors.seeds[0].seed);
  expect(() => childSeed(seed, "a\uD800")).toThrow(RangeError);
  expect(() => namedSecret(seed, "\uDC00b")).toThrow(RangeError);
  // A surrogate pair is well formed, and derives as usual.
  expect(childSeed(seed, "a\uD83D\uDE00").length).toBe(32);
});

test("distinct names and labels derive distinct seeds and secrets", () => {
  const seed = hex(vectors.seeds[0].seed);
  expect(childSeed(seed, "a")).not.toEqual(childSeed(seed, "b"));
  expect(namedSecret(seed, "a")).not.toEqual(namedSecret(seed, "b"));
  expect(childSeed(seed, "a")).not.toEqual(namedSecret(seed, "a"));
});

test("isMldsa65Did accepts every ML-DSA-65 identifier the vectors give", () => {
  for (const entry of vectors.seeds) {
    expect(isMldsa65Did(entry.mldsa65Did)).toBe(true);
  }
});

test("isMldsa65Did refuses an Ed25519 DID, the long form, and a misspelled identifier", () => {
  const did = vectors.seeds[0].mldsa65Did;
  expect(isMldsa65Did(vectors.seeds[0].ed25519Did)).toBe(false);
  expect(isMldsa65Did(vectors.seeds[0].didPeer2)).toBe(false);
  expect(isMldsa65Did(did.slice(0, -1))).toBe(false);
  expect(isMldsa65Did(`${did}1`)).toBe(false);
  expect(isMldsa65Did(did.replace("did:peer:3", "did:peer:4"))).toBe(false);
  expect(isMldsa65Did(did.slice(0, -1) + "0")).toBe(false);
  expect(isMldsa65Did(42)).toBe(false);
});

test("mldsa65Did refuses a public key of the wrong length", () => {
  expect(() => didOfMldsa65Key(new Uint8Array(1951))).toThrow(RangeError);
});

test("a binding statement is the bytes the vectors give", () => {
  for (const entry of vectors.bindingStatements) {
    expect(
      bindingStatement(
        entry.legacy as DIDKey,
        entry.mldsa65Did as PrincipalDID,
      ),
    ).toEqual(hex(entry.bytes));
  }
});

test("a replacement statement is the bytes the vectors give, signed by the old key", () => {
  for (const entry of vectors.replacementStatements) {
    const bytes = replacementStatement(
      entry.legacy as DIDKey,
      entry.oldMldsa65Did as PrincipalDID,
      entry.newMldsa65Did as PrincipalDID,
    );
    expect(bytes).toEqual(hex(entry.bytes));
    expect(
      ed25519.verify(
        hex(entry.signature),
        bytes,
        ed25519.getPublicKey(hex(vectors.seeds[0].ed25519Seed)),
      ),
    ).toBe(true);
  }
});

test("each vector signature proves what the vectors say it proves", () => {
  for (const entry of vectors.signatures) {
    const proof = verifyPrincipalSignature(
      entry.principal,
      hex(entry.payload),
      hex(entry.signature),
    );
    const expected = entry.proof === null
      ? undefined
      : entry.proof === "bound"
      ? {
        kind: "bound",
        legacy: entry.principal,
        mldsa65Did: entry.mldsa65Did,
      }
      : { kind: entry.proof };
    expect({ comment: entry.comment, proof }).toEqual({
      comment: entry.comment,
      proof: expected,
    });
  }
});

test("a signature proves nothing for a DID that names no principal", () => {
  const signature = hex(vectors.signatures[0].signature);
  expect(
    verifyPrincipalSignature(
      "did:web:example.com",
      new Uint8Array(),
      signature,
    ),
  )
    .toBeUndefined();
});

test("a fresh signature made as an ML-DSA-65 key verifies as that ML-DSA-65 key alone", () => {
  const seed = hex(vectors.seeds[1].seed);
  const other = new Mldsa65SigningKey(mldsa65XiFromSeed(seed));
  const principal = didOfMldsa65Key(other.publicKey);
  const payload = new Uint8Array([9, 9, 9]);
  const signature = signAsPrincipal(other, principal, payload);
  expect(verifyPrincipalSignature(principal, payload, signature)).toEqual({
    kind: "mldsa65",
  });
  expect(
    verifyPrincipalSignature(
      vectors.seeds[0].mldsa65Did,
      payload,
      signature,
    ),
  ).toBeUndefined();
});

test("the varsig header and CF1 proof kind are the ones the vectors give", () => {
  expect(MLDSA65_DAG_CBOR_VARSIG).toEqual(hex(vectors.ucanVarsigHeader));
  expect(vectors.cf1ProofKind).toBe("mldsa65");
});

test("the torsion vector satisfies only the cofactored equation, which the verifier does not check", () => {
  const entry = vectors.signatures.find((candidate) =>
    candidate.comment.includes("torsion component")
  )!;
  const legacyKey = ed25519.getPublicKey(hex(vectors.seeds[0].ed25519Seed));
  // `@noble/curves` checks the equation with the cofactor and accepts it,
  // which is what makes the vector tell the two equations apart.
  expect(
    ed25519.verify(hex(entry.signature), hex(entry.payload), legacyKey, {
      zip215: false,
    }),
  ).toBe(true);
  expect(
    verifyPrincipalSignature(
      entry.principal,
      hex(entry.payload),
      hex(entry.signature),
    ),
  ).toBeUndefined();
});
