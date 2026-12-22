/** T-FOLLOW-1 reproduces the Rust corpus including deterministic proofs. */

import { expect } from "@std/expect";

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/releases.json" with {
  type: "json",
};
import {
  decodeStatement,
  encodeStatement,
  SIGNATURE_LENGTH,
  SigningKey,
  signStatement,
  statementBytes,
  statementDigest,
  verifyStatement,
} from "./mod.ts";
import {
  coseSign1WithLength,
  coseToBeSigned,
  readCoseRecord,
} from "@commonfabric/identity/cose";

/** Returns where the payload of a statement starts and ends in its bytes. */
function payloadSpan(record: Uint8Array<ArrayBuffer>) {
  const { payload } = readCoseRecord(record);
  const end = coseSign1WithLength(payload.length) - 3 - SIGNATURE_LENGTH;
  return { start: end - payload.length, end };
}

const records = new Map(Object.entries(vectors.records));
const domainLength = "cf-row/follow-v2\0".length;

/** Returns a private copy so mutations cannot affect later cases. */
function fixture(name: string) {
  const record = records.get(name);
  if (!record) throw new Error("Missing signed fixture");
  return Uint8Array.fromHex(record.bytes);
}

describe("releases", () => {
  it("reproduces every signing payload, proof and digest", () => {
    expect(records.size).toBe(24);
    expect(vectors.cases.length).toBe(52);
    for (const [id, record] of records) {
      const bytes = fixture(id);
      const { payload, signature, key } = readCoseRecord(bytes);
      const signer = new SigningKey(new Uint8Array(32).fill(record.seed));
      expect(signer.sign(coseToBeSigned(payload), true)).toEqual(signature);
      expect(signer.publicKey).toEqual(key);
      expect(sha256(bytes).toHex()).toBe(record.digest);
      if (id === "duplicate pair" || id === "unordered") {
        expect(() => decodeStatement(bytes)).toThrow();
      } else {
        const s = decodeStatement(bytes);
        expect(statementBytes(s.statement).toHex()).toBe(payload.toHex());
        expect(encodeStatement(s).toHex()).toBe(record.bytes);
        expect(statementDigest(s).toHex()).toBe(record.digest);
      }
    }
  });
  it("keeps sink and verb pairs separate and rejects extra grants", () => {
    const { statement: s } = decodeStatement(fixture("replacement"));
    if (
      !("action" in s) || s.action.kind !== "deprecate" ||
      !s.action.replacement?.map
    ) {
      throw new Error("Missing replacement");
    }
    const action = s.action;
    const replacement = s.action.replacement;
    const map = s.action.replacement.map;
    expect(map.sinks).toEqual([[1, 2], [3, 4]]);
    expect(map.verbs).toEqual([[5, 8]]);
    const extra = { ...map, inputs: [[9, 10]] };
    expect(() =>
      statementBytes({
        ...s,
        action: { ...action, replacement: { ...replacement, map: extra } },
      })
    ).toThrow();
  });

  it("binds the server record to the installed release, owner and reach", () => {
    const { statement: s } = decodeStatement(fixture("upgrade"));
    if (!("server" in s)) throw new Error("Missing upgrade");
    expect(s.publisher).toBe(new SigningKey(new Uint8Array(32).fill(1)).did);
    expect(s.owner).toBe(new SigningKey(new Uint8Array(32).fill(6)).did);
    expect(s.releaseDigest.toHex()).toBe(vectors.records.first.digest);
    expect(s.priorPlan).toEqual(new Uint8Array(32).fill(16));
    expect(s.newPlan).toEqual(new Uint8Array(32).fill(17));
    expect(new TextDecoder().decode(s.reach)).toBe("sink:1");
    expect(new TextDecoder().decode(s.difference)).toBe("+sink:1");
    expect(s.position).toBe(0xffff_ffff_ffff_ffffn);
  });

  it("signs a new statement with the handed-over publisher", () => {
    const key = new SigningKey(new Uint8Array(32).fill(2));
    const prior = decodeStatement(fixture("handover"));
    const { statement: s } = decodeStatement(fixture("successor"));
    if (!("action" in s)) throw new Error("Missing release");
    const signed = signStatement(
      { ...s, previous: statementDigest(prior) },
      key,
    );
    expect(verifyStatement(signed, prior, key.did, 10n)).toBe(true);
  });

  for (const c of vectors.cases) {
    it((c.ok ? "accepts " : "rejects ") + c.name, () => {
      let bytes = fixture(c.id);
      const { start, end } = payloadSpan(bytes);
      switch (c.change) {
        case "":
          break;
        case "signature":
          // The first byte of the signature, after the head of its byte
          // string.
          bytes[end + 3] ^= 1;
          break;
        case "payload":
          bytes[end - 1] ^= 1;
          break;
        case "truncated":
          bytes = bytes.slice(0, -1);
          break;
        case "trailing":
          bytes = Uint8Array.fromHex(bytes.toHex() + "00");
          break;
        case "tag":
          bytes[start + domainLength] = 255;
          break;
        case "flag":
          bytes[start + domainLength + 1 + 114 + 32 + 8] = 2;
          break;
        default:
          throw new Error("Unknown mutation");
      }
      const prior = c.previous
        ? decodeStatement(fixture(c.previous))
        : undefined;
      const check = () =>
        verifyStatement(
          decodeStatement(bytes),
          prior,
          c.expected,
          BigInt(c.time),
        );
      if (c.ok) expect(check()).toBe(true);
      else expect(check).toThrow();
    });
  }
});
