/** T-IDENT-1 checks the same signed statements and verdicts as Rust. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/delegations.json" with {
  type: "json",
};
import {
  createProfile,
  decodeDelegation,
  decodeRevocation,
  decodeScope,
  delegationBytes,
  encodeDelegation,
  encodeRevocation,
  encodeScope,
  fullScope,
  issueDelegation,
  PRINCIPAL_SIGNATURE_LENGTH,
  revokes,
  SigningKey,
  signRevocation,
  verifyChain,
  verifyControl,
  verifyDelegation,
  verifyRevocation,
} from "./mod.ts";

/** Selects one fixture by name and changes at most one field. */
function bytes(table: Record<string, string>, name: string, change?: string) {
  const original = table[name];
  const data = Uint8Array.fromHex(original);
  switch (change) {
    case undefined:
      return data;
    case "tampered":
      data[data.length - 1] ^= 1;
      return data;
    case "trailing":
      return Uint8Array.fromHex(original + "00");
    case "truncated":
      return data.slice(0, -1);
    default: {
      const proof: Record<string, string> = vectors.proof;
      if (change.startsWith("legacy")) {
        return Uint8Array.fromHex(proof[change.slice(6)]);
      }
      return Uint8Array.fromHex(
        original.slice(0, -2 * PRINCIPAL_SIGNATURE_LENGTH) + proof[change],
      );
    }
  }
}

/** Returns the verified principal, or no principal on refusal. */
function verify(test: typeof vectors.cases[number]) {
  const time = BigInt(test.time ?? 200);
  const chain = test.chain.map((n) =>
    decodeDelegation(bytes(vectors.links, n, test.change))
  );
  const signer = vectors.keys[test.signer];
  const scope = test.scope === undefined
    ? undefined
    : decodeScope(Uint8Array.fromHex(test.scope));
  if (test.record) {
    const record = decodeRevocation(
      bytes(vectors.records, test.record, test.change),
    );
    return verifyRevocation(record, chain, time, () => false)
      ? record.issuer
      : null;
  }
  const record = test.revoked &&
    decodeRevocation(bytes(vectors.records, test.revoked));
  if (record && !verifyRevocation(record, [], time, () => false)) return null;
  if (
    test.profile !== undefined &&
    !verifyControl(chain[0], vectors.keys[test.profile], time)
  ) return null;
  const authority = verifyChain(
    chain,
    signer,
    scope,
    time,
    (link) => !!record && revokes(record, link),
  );
  expect(authority.issuer).toBe(vectors.keys[0]);
  expect(authority.scope).toEqual(scope ?? chain.at(-1)?.scope ?? fullScope);
  expect(authority.actsFor).toBe(
    chain.some((link) => link.kind === "acts-for"),
  );
  expect(authority.expires).toBe(chain.at(-1)?.expires);
  return authority.principal;
}

describe("delegation", () => {
  for (const test of vectors.cases) {
    it("returns the shared verdict for " + test.name, () => {
      let actual;
      try {
        actual = verify(test);
      } catch (error) {
        if (!(error instanceof TypeError || error instanceof RangeError)) {
          throw error;
        }
        actual = null;
      }
      expect(actual).toBe(
        test.actor === null ? null : vectors.keys[test.actor],
      );
    });
  }
  it("reproduces each canonical proof from the issuer's seed", () => {
    for (const [name, hex] of Object.entries(vectors.links)) {
      if (name.startsWith("perpetual")) continue;
      const link = decodeDelegation(Uint8Array.fromHex(hex));
      const key = new SigningKey(
        new Uint8Array(32).fill(vectors.keys.indexOf(link.issuer) + 1),
      );
      expect(encodeDelegation(link).toHex()).toBe(hex);
      expect(key.sign(delegationBytes(link), true)).toEqual(link.signature);
    }
    for (const hex of Object.values(vectors.records)) {
      expect(
        encodeRevocation(decodeRevocation(Uint8Array.fromHex(hex))).toHex(),
      ).toBe(hex);
    }
  });
  it("issues distinct IDs and checks a representative's revocation", () => {
    const key = new SigningKey();
    const device = new SigningKey();
    const issue = () =>
      issueDelegation(key, {
        delegate: device.did,
        kind: "represents",
        scope: fullScope,
        notBefore: 0n,
        expires: 0xffff_ffff_ffff_ffffn,
      });
    const link = issue();
    expect(verifyDelegation(link, 1n)).toBe(true);
    expect(issue().id).not.toEqual(link.id);
    const record = signRevocation(device, key.did, link.id);
    expect(verifyRevocation(record, [link], 1n, () => false)).toBe(true);
    expect(() => verifyRevocation(record, [link], 1n, () => true)).toThrow();
    expect(revokes(record, link)).toBe(true);
    expect(revokes(record, issue())).toBe(false);
  });
  it("records only the public profile statement", async () => {
    const recorded: Uint8Array[] = [];
    const control = await createProfile(vectors.keys[0], 0n, (bytes) => {
      recorded.push(bytes);
      return Promise.resolve();
    });
    expect(recorded).toEqual([encodeDelegation(control)]);
    expect(verifyControl(control, control.issuer, 0n)).toBe(true);
    expect(control.delegate).toBe(vectors.keys[0]);
  });

  it("keeps the verified scope independent of caller buffers", () => {
    const link = decodeDelegation(bytes(vectors.links, "bounded"));
    const result = verifyChain(
      [link],
      link.delegate,
      undefined,
      200n,
      () => false,
    );
    const before = encodeScope(result.scope);
    if (link.scope.verbs === "all") throw new Error("Expected finite verbs");
    link.scope.verbs[0][0].fill(0);
    expect(encodeScope(result.scope)).toEqual(before);
    const extra = { ...link, legacy: true };
    expect(() => encodeDelegation(extra)).toThrow();
    const record = {
      ...decodeRevocation(bytes(vectors.records, "id")),
      legacy: true,
    };
    expect(() => encodeRevocation(record)).toThrow();
  });

  it("refuses duplicate sets, invalid flags and malformed text", () => {
    const id = vectors.keys[0];
    expect(() => encodeScope({ ...fullScope, spaces: [id, id] })).toThrow();
    expect(() =>
      encodeScope({ ...fullScope, verbs: [[new Uint8Array(32), "\ud800"]] })
    ).toThrow();
    const data = encodeScope(fullScope);
    data[data.length - 1] = 2;
    expect(() => decodeScope(data)).toThrow();
  });
});
