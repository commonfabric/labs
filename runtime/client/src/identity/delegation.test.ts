/** T-IDENT-1 checks the same signed statements and verdicts as Rust. */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../../core/identity/tests/vectors/delegations.json" with {
  type: "json",
};
import extra from "../../../core/identity/tests/vectors/reads-for.json" with {
  type: "json",
};
import bound from "../../../core/identity/tests/vectors/server-delegations.json" with {
  type: "json",
};
import {
  createProfile,
  decodeDelegation,
  decodeRevocation,
  decodeScope,
  decodeStatement,
  delegationBytes,
  encodeDelegation,
  encodeRevocation,
  encodeScope,
  everythingScope,
  fullScope,
  holdsOn,
  isControl,
  issueDelegation,
  PUBLIC_KEY_LENGTH,
  revokes,
  type Role,
  scopeWithin,
  SIGNATURE_LENGTH,
  SigningKey,
  signRevocation,
  verifyChain,
  verifyControl,
  verifyDelegation,
  verifyReadsFor,
  verifyRevocation,
  verifyStatement,
} from "./mod.ts";
import {
  COSE_KEY_ITEM_LENGTH,
  coseRecord,
  coseSign1WithLength,
  coseToBeSigned,
  readCoseRecord,
} from "@commonfabric/identity/cose";

// A proof that stands in for a record's signature and key holds both.
const SIGNED_LENGTH = SIGNATURE_LENGTH + PUBLIC_KEY_LENGTH;

/** Returns where the payload of a record starts and ends in its bytes. */
function payloadSpan(record: Uint8Array<ArrayBuffer>) {
  const { payload } = readCoseRecord(record);
  const end = coseSign1WithLength(payload.length) - 3 - SIGNATURE_LENGTH;
  return { start: end - payload.length, end };
}

const links = {
  ...vectors.links,
  ...Object.fromEntries(
    Object.entries(extra.links).map(([name, link]) => [name, link.bytes]),
  ),
};
const records = { ...vectors.records, ...extra.records };
const cases = [...vectors.cases, ...extra.cases];

/** Selects one fixture by name and changes at most one field. */
function bytes(table: Record<string, string>, name: string, change?: string) {
  const original = table[name];
  if (!original) throw new Error("Missing statement fixture");
  const data = Uint8Array.fromHex(original);
  switch (change) {
    case undefined:
      return data;
    case "tampered":
      // The last byte of the signature, which the key's byte string
      // follows.
      data[data.length - COSE_KEY_ITEM_LENGTH - 1] ^= 1;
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
      const other = Uint8Array.fromHex(proof[change]);
      if (other.length === SIGNED_LENGTH) {
        // Another signature and key take the record's places.
        return coseRecord(
          readCoseRecord(data).payload,
          other.subarray(0, SIGNATURE_LENGTH),
          other.subarray(SIGNATURE_LENGTH),
        );
      }
      // A proof of another form follows the payload as it is.
      return Uint8Array.of(
        ...data.subarray(0, payloadSpan(data).end),
        ...other,
      );
    }
  }
}

/** Returns the verified principal, or no principal on refusal. */
function verify(test: typeof cases[number]) {
  const change = "change" in test ? test.change : undefined;
  const time = BigInt(test.time ?? 200);
  const chain = test.chain.map((n) =>
    decodeDelegation(bytes(links, n, change))
  );
  const signer = vectors.keys[test.signer];
  const scope = test.scope === undefined
    ? undefined
    : decodeScope(Uint8Array.fromHex(test.scope));
  if (test.record) {
    const record = decodeRevocation(
      bytes(records, test.record, change),
    );
    return verifyRevocation(record, chain, time, () => false)
      ? record.issuer
      : null;
  }
  const record = test.revoked &&
    decodeRevocation(bytes(records, test.revoked));
  if (record && !verifyRevocation(record, [], time, () => false)) return null;
  if (
    "profile" in test && test.profile !== undefined &&
    !verifyControl(chain[0], vectors.keys[test.profile], time)
  ) return null;
  const authority = verifyChain(
    chain,
    signer,
    scope,
    time,
    (link) => !!record && revokes(record, link),
  );
  if ("grant" in test && test.grant) {
    const grant = decodeDelegation(bytes(links, test.grant));
    const read = verifyReadsFor(
      authority,
      grant,
      time,
      (link) => !!record && revokes(record, link),
    );
    if (!test.read) throw new Error("Unexpected read grant");
    expect(read.readsForPrincipal).toBe(vectors.keys[test.read.principal]);
    expect(read.expires).toBe(BigInt(test.read.expires));
    expect(encodeScope(read.scope).toHex()).toBe(test.read.scope);
    if (test.request) {
      const requested = decodeScope(Uint8Array.fromHex(test.request));
      expect(scopeWithin(requested, read.scope)).toBe(test.allowed);
    }
  }
  expect(authority.issuer).toBe(vectors.keys[0]);
  const last = chain.at(-1);
  expect(authority.scope).toEqual(
    scope ?? (last && !isControl(last) ? last.scope : everythingScope),
  );
  expect(authority.actsFor).toBe(
    chain.some((link) => link.kind === "acts-for"),
  );
  expect(authority.expires).toBe(chain.at(-1)?.expires);
  return authority.principal;
}

describe("delegation", () => {
  for (const test of cases) {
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
      expect(link.issuerKey).toEqual(key.publicKey);
      expect(key.sign(coseToBeSigned(delegationBytes(link)), true))
        .toEqual(link.signature);
    }
    for (const hex of Object.values(records)) {
      expect(
        encodeRevocation(decodeRevocation(Uint8Array.fromHex(hex))).toHex(),
      ).toBe(hex);
    }
  });
  it("reproduces the signed bytes for read grants and chain checks", () => {
    for (const hex of Object.values(extra.records)) {
      const record = decodeRevocation(Uint8Array.fromHex(hex));
      expect(verifyRevocation(record, [], 200n, () => false)).toBe(true);
    }
    for (const { bytes, signedBy } of Object.values(extra.links)) {
      const wire = Uint8Array.fromHex(bytes);
      const link = decodeDelegation(wire);
      const key = new SigningKey(new Uint8Array(32).fill(signedBy + 1));
      expect(encodeDelegation(link)).toEqual(wire);
      expect(delegationBytes(link)).toEqual(readCoseRecord(wire).payload);
      expect(link.issuerKey).toEqual(key.publicKey);
      expect(key.sign(coseToBeSigned(delegationBytes(link)), true))
        .toEqual(link.signature);
    }
  });

  describe("the server a delegation names (T-IDENT-18)", () => {
    const named = (name: string) =>
      decodeDelegation(
        Uint8Array.fromHex((bound.links as Record<string, string>)[name]),
      );

    for (const test of bound.cases) {
      it(`returns \`${test.accepted}\` from \`holdsOn()\` for ${test.name}`, () => {
        const chain = test.chain.map(named);

        // The chain itself verifies for any reader.
        verifyChain(
          chain,
          chain.at(-1)!.delegate,
          undefined,
          200n,
          () => false,
        );
        expect(chain.every((link) => holdsOn(link, bound.keys[test.server])))
          .toBe(test.accepted);
      });
    }

    it("reproduces each link from the issuer's seed", () => {
      for (const [name, hex] of Object.entries(bound.links)) {
        const link = named(name);
        const key = new SigningKey(
          new Uint8Array(32).fill(bound.keys.indexOf(link.issuer) + 1),
        );

        expect(encodeDelegation(link).toHex()).toBe(hex);
        expect(key.sign(coseToBeSigned(delegationBytes(link)), true))
          .toEqual(link.signature);
      }
    });

    it("throws given a statement that names a server and no expiry", () => {
      expect(() => decodeDelegation(Uint8Array.fromHex(bound.refused)))
        .toThrow(TypeError);
    });

    it("throws given an expiring delegation to issue without a server", () => {
      expect(() =>
        issueDelegation(new SigningKey(), {
          delegate: bound.keys[0],
          kind: "represents",
          scope: fullScope,
          notBefore: 0n,
          expires: 100n,
        })
      ).toThrow(TypeError);
    });

    it("verifies a release statement a delegate signed, whatever server its delegation names", () => {
      for (const hex of Object.values(bound.releases)) {
        const signed = decodeStatement(Uint8Array.fromHex(hex));

        expect(verifyStatement(signed, undefined, bound.keys[0], 200n))
          .toBe(true);
        // The delegation had expired at the time the source recorded.
        expect(() => verifyStatement(signed, undefined, bound.keys[0], 500n))
          .toThrow(TypeError);
      }
    });
  });

  it("requires a reader scope and expiry for `reads-for`", () => {
    const key = new SigningKey();
    const profile = vectors.keys[0];
    const issue = (role: Role, expires?: bigint) =>
      issueDelegation(key, {
        delegate: profile,
        server: vectors.keys[1],
        kind: "reads-for",
        scope: { ...fullScope, role },
        notBefore: 0n,
        expires,
      });
    for (const role of ["owner", "writer", "sender"] as const) {
      expect(() => issue(role, 100n)).toThrow();
    }
    expect(() => issue("reader")).toThrow();
    const grant = issue("reader", 100n);
    const session = verifyChain([], profile, undefined, 0n, () => false);
    const read = verifyReadsFor(session, grant, 0n, () => false);
    expect(read.readsForPrincipal).toBe(key.did);

    const wire = encodeDelegation(grant);
    const kind = payloadSpan(wire).start + "cf-row/delegation-v3\0".length +
      grant.id.length + grant.issuer.length + grant.delegate.length +
      vectors.keys[1].length;
    expect(wire[kind]).toBe(2);
    wire[kind] = 3;
    expect(() => decodeDelegation(wire)).toThrow();
    wire[kind] = 0;
    expect(verifyDelegation(decodeDelegation(wire), 0n)).toBe(false);

    wire[kind] = 2;
    const scope = kind + 1 + Uint32Array.BYTES_PER_ELEMENT;
    wire.set(encodeScope(fullScope), scope);
    expect(() => decodeDelegation(wire)).toThrow();
  });

  it("issues distinct IDs and checks a representative's revocation", () => {
    const key = new SigningKey();
    const device = new SigningKey();
    const issue = () =>
      issueDelegation(key, {
        delegate: device.did,
        server: vectors.keys[1],
        kind: "represents",
        scope: fullScope,
        notBefore: 0n,
        expires: 0xffff_ffff_ffff_ffffn,
      });
    const link = issue();
    expect(verifyDelegation(link, 1n)).toBe(true);
    expect(issue().id).not.toEqual(link.id);
    expect(() => signRevocation(device, key.did, link.id)).toThrow();
    const direct = signRevocation(key, key.did, link.id);
    expect(verifyRevocation(direct, [], 1n, () => false)).toBe(true);
    expect(verifyRevocation(direct, [link], 1n, () => false)).toBe(false);
    const record = signRevocation(device, key.did, link.id, [link], 1n);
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

  it("adds one byte for a scope that grants browsing, as Rust writes it", () => {
    const plain = encodeScope(fullScope);
    const browsing = encodeScope(everythingScope);
    expect(browsing.toHex()).toBe(plain.toHex() + "01");
    expect(decodeScope(browsing)).toEqual(everythingScope);
    expect(decodeScope(plain)).toEqual(fullScope);
    expect(() => decodeScope(Uint8Array.fromHex(plain.toHex() + "00")))
      .toThrow();
  });

  it("conveys browsing only through links that each grant it", () => {
    const person = new SigningKey(new Uint8Array(32).fill(1));
    const device = new SigningKey(new Uint8Array(32).fill(2));
    const agent = new SigningKey(new Uint8Array(32).fill(3));
    const server = new SigningKey(new Uint8Array(32).fill(4)).did;
    const link = (
      from: SigningKey,
      to: SigningKey,
      kind: "represents" | "acts-for",
      scope: typeof fullScope,
    ) =>
      issueDelegation(from, {
        delegate: to.did,
        server,
        kind,
        scope,
        notBefore: 0n,
        expires: 10n,
      });
    const direct = verifyChain(
      [link(person, agent, "acts-for", everythingScope)],
      agent.did,
      undefined,
      1n,
      () => false,
    );
    expect(direct.scope.browse).toBe(true);
    expect(() =>
      verifyChain(
        [
          link(person, device, "represents", fullScope),
          link(device, agent, "acts-for", everythingScope),
        ],
        agent.did,
        undefined,
        1n,
        () => false,
      )
    ).toThrow();
  });
});
