import { expect } from "@std/expect";

import { type DagCborValue, encodeDagCbor } from "../src/dag-cbor.ts";
import {
  decodeDelegation,
  DELEGATION_TAG,
  delegationCid,
  delegationCovers,
  DelegationError,
  issueDelegation,
  MLDSA65_DAG_CBOR_VARSIG,
  verifyDelegation,
} from "../src/delegation.ts";
import { Identity } from "../src/identity.ts";
import { HYBRID_SIGNATURE_LENGTH } from "../src/principal.ts";
import vectors from "./vectors/hybrid-identity.json" with { type: "json" };
import { test } from "@commonfabric/test-support/test";

const profile = Identity.fromSeed(new Uint8Array(32).fill(1));
const core = Identity.fromSeed(new Uint8Array(32).fill(2));

const nonce = Uint8Array.fromHex("d67014047b63920401cc607e");

const issue = () =>
  issueDelegation(profile, {
    aud: core.did(),
    sub: profile.did(),
    cmd: "/memory",
    pol: [],
    nonce,
  });

/** The delegation `profile` issues to `core` over its own space with `nonce`. */
const ISSUED = await issue();

/** An envelope around `fields`, with `ISSUED`'s signature, for decoding. */
const envelope = (
  fields: DagCborValue,
  header: Uint8Array = MLDSA65_DAG_CBOR_VARSIG,
  tag: string = DELEGATION_TAG,
): Uint8Array =>
  encodeDagCbor([ISSUED.signature, { h: header, [tag]: fields }]);

const fields = (
  extra: { [key: string]: DagCborValue } = {},
): DagCborValue => ({
  iss: profile.did(),
  aud: core.did(),
  sub: profile.did(),
  cmd: "/memory",
  pol: [],
  nonce,
  exp: null,
  ...extra,
});

test("issueDelegation() returns the envelope of its issuer's principal signature and the signed payload", () => {
  expect(ISSUED.bytes).toEqual(envelope(fields()));
  expect(ISSUED.signature.length).toBe(HYBRID_SIGNATURE_LENGTH);
  expect(ISSUED.payload.iss).toBe(profile.did());
});

test("issueDelegation() returns a CID in the form UCAN requires, which begins `zdpu`", async () => {
  const delegation = await issue();
  expect(delegation.cid.startsWith("zdpu")).toBe(true);
  expect(await delegationCid(delegation.bytes)).toBe(delegation.cid);
});

test("issueDelegation() returns different bytes for two delegations that differ only in nonce", async () => {
  const first = await issueDelegation(profile, {
    aud: core.did(),
    sub: profile.did(),
    cmd: "/memory",
    pol: [],
  });
  const second = await issueDelegation(profile, {
    aud: core.did(),
    sub: profile.did(),
    cmd: "/memory",
    pol: [],
  });
  expect(first.cid).not.toBe(second.cid);
});

test("issueDelegation() throws for a command that is not a path", async () => {
  await expect(
    issueDelegation(profile, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "memory",
      pol: [],
    }),
  ).rejects.toThrow(DelegationError);
});

test("issueDelegation() throws a `DelegationError` naming a field that is not a principal's DID", async () => {
  const issueWith = (extra: object) =>
    issueDelegation(profile, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
      ...extra,
    });
  const notPrincipal = "did:web:example.com";

  await expect(issueWith({ aud: notPrincipal })).rejects.toThrow(
    "aud is not a principal's DID",
  );
  await expect(issueWith({ sub: notPrincipal })).rejects.toThrow(
    "sub is not a principal's DID or null",
  );
});

test("issueDelegation() throws a `DelegationError` for an empty nonce or a non-empty policy", async () => {
  const issueWith = (extra: object) =>
    issueDelegation(profile, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
      ...extra,
    });

  await expect(issueWith({ nonce: new Uint8Array() })).rejects.toThrow(
    "nonce is empty",
  );
  await expect(issueWith({ pol: [["==", ".x", 1]] })).rejects.toThrow(
    "pol is not empty",
  );
});

test("issueDelegation() throws the error its signer fails with", async () => {
  const failure = new Error("the signer is gone");
  const failing = {
    did: () => profile.did(),
    namedSecret: (label: string) => profile.namedSecret(label),
    verifier: profile.verifier,
    keyPair: profile.keyPair,
    sign: () => Promise.resolve({ error: failure }),
  };

  await expect(
    issueDelegation(failing, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
    }),
  ).rejects.toBe(failure);
});

test("decodeDelegation() throws for an envelope that is not a signature and a payload", async () => {
  const signed = { h: MLDSA65_DAG_CBOR_VARSIG, [DELEGATION_TAG]: fields() };
  for (
    const value of [
      {},
      [ISSUED.signature],
      [ISSUED.signature, signed, null],
    ]
  ) {
    await expect(decodeDelegation(encodeDagCbor(value))).rejects.toThrow(
      "envelope is not a two-element array",
    );
  }
  await expect(decodeDelegation(encodeDagCbor(["signature", signed])))
    .rejects.toThrow("envelope signature is not bytes");
});

test("decodeDelegation() throws for a field of the wrong kind", async () => {
  const wrongKinds: { [key: string]: DagCborValue }[] = [
    { iss: 7 },
    { sub: 7 },
    { pol: {} },
    { nonce: "nonce" },
    { exp: "never" },
    { nbf: "now" },
  ];
  for (const extra of wrongKinds) {
    await expect(decodeDelegation(envelope(fields(extra)))).rejects.toThrow(
      "delegation payload has a field of the wrong kind",
    );
  }
});

test("decodeDelegation() returns the signed fields and CID of the issued bytes", async () => {
  const delegation = await decodeDelegation(ISSUED.bytes);
  expect(delegation.payload).toEqual({
    iss: profile.did(),
    aud: core.did(),
    sub: profile.did(),
    cmd: "/memory",
    pol: [],
    nonce,
    exp: null,
  });
  expect(delegation.cid).toBe(ISSUED.cid);
  expect(delegation.signature).toEqual(ISSUED.signature);
});

test("decodeDelegation() returns the fields of a delegation with an expiry and a start", async () => {
  const issued = await issueDelegation(core, {
    aud: profile.did(),
    sub: profile.did(),
    cmd: "/memory/session.open",
    pol: [],
    exp: 2_000_000,
    nbf: 1_000_000,
  });
  const decoded = await decodeDelegation(issued.bytes);
  expect(decoded.payload.exp).toBe(2_000_000);
  expect(decoded.payload.nbf).toBe(1_000_000);
});

test("decodeDelegation() throws for bytes that are not DAG-CBOR", async () => {
  await expect(decodeDelegation(new Uint8Array([0xff]))).rejects.toThrow(
    DelegationError,
  );
});

test("decodeDelegation() throws for a non-empty policy", async () => {
  await expect(decodeDelegation(envelope(fields({ pol: [["==", ".x", 1]] }))))
    .rejects.toThrow(DelegationError);
});

test("decodeDelegation() throws for a field the shape does not have", async () => {
  await expect(decodeDelegation(envelope(fields({ meta: {} }))))
    .rejects.toThrow(DelegationError);
});

test("decodeDelegation() returns a `null` subject, which UCAN allows", async () => {
  const decoded = await decodeDelegation(envelope(fields({ sub: null })));
  expect(decoded.payload.sub).toBeNull();
});

test("decodeDelegation() throws for an envelope with another tag or another varsig header", async () => {
  await expect(
    decodeDelegation(envelope(fields(), undefined, "ucan/inv@1.0.0")),
  ).rejects.toThrow(DelegationError);
  await expect(
    decodeDelegation(envelope(fields(), new Uint8Array([0x34, 0x01]))),
  ).rejects.toThrow(DelegationError);
});

test("verifyDelegation() resolves for a delegation its issuer signed", async () => {
  await expect(verifyDelegation(await decodeDelegation(ISSUED.bytes)))
    .resolves.toBeUndefined();
});

test("verifyDelegation() throws for a delegation whose payload was changed after signing", async () => {
  const forged = await decodeDelegation(envelope(fields({ cmd: "/" })));
  await expect(verifyDelegation(forged)).rejects.toThrow(DelegationError);
});

test("verifyDelegation() throws for a delegation signed by a key other than its issuer", async () => {
  const issued = await issueDelegation(core, {
    aud: core.did(),
    sub: profile.did(),
    cmd: "/memory",
    pol: [],
    nonce,
  });
  const claimed = await decodeDelegation(
    envelope(fields({ iss: core.did(), aud: core.did() })),
  );
  // Same fields as `issued` less the signer: the signature is the
  // profile's, and the issuer named is the core.
  expect(claimed.payload).toEqual(issued.payload);
  await expect(verifyDelegation(claimed)).rejects.toThrow(DelegationError);
});

test("MLDSA65_DAG_CBOR_VARSIG is the varsig header the identity vectors give", () => {
  expect(MLDSA65_DAG_CBOR_VARSIG).toEqual(
    Uint8Array.fromHex(vectors.ucanVarsigHeader),
  );
});

test("delegationCovers() returns `true` for an equal command or one under the delegated path", () => {
  expect(delegationCovers("/memory", "/memory")).toBe(true);
  expect(delegationCovers("/memory", "/memory/session.open")).toBe(true);
  expect(delegationCovers("/", "/memory/session.open")).toBe(true);
});

test("decodeDelegation() keeps a leading U+FEFF in a text field, so a changed command is refused rather than read as the original", async () => {
  // `ISSUED`'s signature covers `/memory`. The same envelope with the
  // command re-encoded as `\ufeff/memory` carries a different text, which
  // is not a command path, so decoding refuses it; a decoder that dropped
  // the character would read the altered bytes as the signed delegation.
  await expect(decodeDelegation(envelope(fields({ cmd: "\ufeff/memory" }))))
    .rejects.toThrow("cmd is not a command path");
});

test("issueDelegation() throws a `DelegationError` for a negative expiry or start", async () => {
  await expect(
    issueDelegation(profile, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
      exp: -1,
    }),
  ).rejects.toThrow(DelegationError);
  await expect(
    issueDelegation(profile, {
      aud: core.did(),
      sub: profile.did(),
      cmd: "/memory",
      pol: [],
      nbf: -1,
    }),
  ).rejects.toThrow(DelegationError);
});

test("delegationCovers() returns `false` for a command beside or above the delegated path", () => {
  expect(delegationCovers("/memory/session.open", "/memory")).toBe(false);
  expect(delegationCovers("/memory", "/memorydb")).toBe(false);
  expect(delegationCovers("/memory", "/")).toBe(false);
});
