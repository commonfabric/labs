import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import vectors from "../../../core/abi/vectors/open.json" with {
  type: "json",
};
import {
  decodeDetachedDelegation,
  keyThumbprint,
  SigningKey,
  verifyChain,
  verifySignature,
} from "../../src/identity/mod.ts";
import {
  coseSign1,
  coseToBeSigned,
  decodeControl,
  encodeControl,
  invitesBack,
  type Open,
  readCoseSign1,
} from "../../src/protocol/mod.ts";

const utf8 = new TextEncoder();

/** The bytes the fixture's signer signs to answer its challenge (CONN-8). */
const challenge = Uint8Array.of(
  ...utf8.encode("cf-row/open-v2\0"),
  ...Uint8Array.fromHex(vectors.nonce),
  ...utf8.encode(vectors.identity + vectors.authority),
);

function decodeOpen(hex: string) {
  const open = decodeControl(Uint8Array.fromHex(hex));
  if (open.kind !== "open") throw new Error("Expected open");
  return open;
}

/**
 * Applies the rule a server applies to the proof of an `open`.
 *
 * @returns The signer's identifier, or `undefined` when the check fails.
 */
function signerOf(open: Open) {
  return verifySignature(
    open.signingKey,
    coseToBeSigned(challenge),
    readCoseSign1(open.signature),
  );
}

describe("session", () => {
  describe("decodeControl()", () => {
    it("returns the signer's public key and a `COSE_Sign1` as two fields of an `open`, which verify as the signer", () => {
      const open = decodeOpen(vectors.valid);
      const key = new SigningKey(Uint8Array.fromHex(vectors.seed));
      const signature = key.sign(coseToBeSigned(challenge), true);

      expect(open.signingKey).toEqual(key.publicKey);
      expect(open.signature).toEqual(coseSign1(signature));
      expect(signerOf(open)).toBe(vectors.signer);
    });

    for (const { name, hex, decodes } of vectors.refused) {
      if (decodes) {
        it(`returns an \`open\` with ${name}, which does not verify`, () => {
          expect(signerOf(decodeOpen(hex))).toBeUndefined();
        });
      } else {
        it(`throws given an \`open\` with ${name}`, () => {
          expect(() => decodeOpen(hex)).toThrow(TypeError);
        });
      }
    }

    it("returns a delegation without its issuer's key and that key in `keys`, which verify as a session of the issuer", () => {
      const open = decodeOpen(vectors.delegated);
      const person = new SigningKey(Uint8Array.fromHex(vectors.principalSeed));
      const chain = open.chain.map((link) =>
        decodeDetachedDelegation(
          link,
          (issuer) => issuer === person.did ? open.keys?.[0] : undefined,
        )
      );

      expect(open.keys).toEqual([person.publicKey]);
      expect(
        verifyChain(
          chain,
          vectors.signer,
          undefined,
          BigInt(vectors.time),
          () => false,
        ).principal,
      ).toBe(vectors.principal);
    });

    it("returns no `keys` for an `open` that leaves them out, whose delegation then names an issuer with no key", () => {
      const open = decodeOpen(vectors.missingKey);

      expect(open.keys).toBeUndefined();
      expect(() => decodeDetachedDelegation(open.chain[0], () => undefined))
        .toThrow(TypeError);
    });

    it("returns the thumbprint as the signing key of an `open` that names a key by its thumbprint", () => {
      const key = new SigningKey(Uint8Array.fromHex(vectors.seed));

      expect(decodeOpen(vectors.unknownKey).signingKey)
        .toEqual(keyThumbprint(key.publicKey));
      expect(keyThumbprint(key.publicKey).toHex()).toBe(vectors.thumbprint);
    });

    it('returns "unknown" given a `closing` with a number that no reason has', () => {
      const bytes = encodeControl({ kind: "closing", reason: "protocol" });
      bytes[bytes.length - 1]++;
      expect(decodeControl(bytes))
        .toEqual({ kind: "closing", reason: "unknown" });
    });
  });

  describe("encodeControl()", () => {
    it("returns a `closing` whose last byte is the number of its reason", () => {
      const reasons = [
        "restart",
        "expired",
        "authority",
        "features",
        "protocol",
      ] as const;
      for (const [number, reason] of reasons.entries()) {
        const bytes = encodeControl({ kind: "closing", reason });
        expect(bytes.at(-1)).toBe(number);
        expect(decodeControl(bytes)).toEqual({ kind: "closing", reason });
      }
    });

    it("returns the bytes an `open` was decoded from", () => {
      expect(encodeControl(decodeOpen(vectors.valid)).toHex())
        .toBe(vectors.valid);
    });

    it("throws given an `open` whose keys are not each 1,952 bytes, though they add up to two keys", () => {
      const open = decodeOpen(vectors.delegated);
      const keys = [new Uint8Array(1951), new Uint8Array(1953)];

      expect(() => encodeControl({ ...open, keys })).toThrow(
        "Invalid session keys",
      );
    });
  });

  describe("an end of the session with an unknown reason (CONN-27)", () => {
    for (
      const end of [
        { kind: "refused", reason: "unknown", features: [] },
        { kind: "closing", reason: "unknown" },
      ] as const
    ) {
      it(
        "decodes a `" + end.kind + "`, and invites back only with a time",
        () => {
          const read = (retryAfterMs?: number) => {
            const message = decodeControl(encodeControl({
              ...end,
              ...(retryAfterMs !== undefined && { retryAfterMs }),
            }));
            if (message.kind !== "refused" && message.kind !== "closing") {
              throw new Error("Unexpected control");
            }
            return message;
          };
          expect(read().reason).toBe("unknown");
          expect(invitesBack(read())).toBe(false);
          expect(read(0).retryAfterMs).toBe(0);
          expect(invitesBack(read(0))).toBe(true);
        },
      );
    }

    it("does not invite back after a known reason that states a time", () => {
      expect(invitesBack({
        kind: "closing",
        reason: "features",
        retryAfterMs: 5,
      })).toBe(false);
    });
  });

  describe("the held plans of an `open`", () => {
    const hashes = [1, 2].map((value) => new Uint8Array(32).fill(value));
    const open = {
      ...decodeOpen(vectors.valid),
      clientKind: "engine" as const,
      core: { formats: [1], profiles: ["ab".repeat(32)] },
    };

    it("are the same after encoding and decoding", () => {
      const decoded = decodeControl(encodeControl({
        ...open,
        firstView: "cf://server.invalid/did",
        heldPlans: hashes,
      }));

      if (decoded.kind !== "open") throw new Error("Expected open");
      expect(decoded.heldPlans).toEqual(hashes);
      expect(decoded.firstView).toBe("cf://server.invalid/did");
    });

    it("have no field when there are none", () => {
      const bytes = encodeControl({ ...open, heldPlans: [] });

      expect(bytes).toEqual(encodeControl(open));
    });

    it("are distinct hashes in increasing order, at most 64", () => {
      const many = Array.from(
        { length: 65 },
        (_, value) => new Uint8Array(32).fill(value),
      );

      for (
        const heldPlans of [
          hashes.toReversed(),
          [hashes[0], hashes[0]],
          [new Uint8Array(31)],
          many,
        ]
      ) {
        expect(() => encodeControl({ ...open, heldPlans })).toThrow(TypeError);
      }
      expect(() => encodeControl({ ...open, heldPlans: many.slice(1) })).not
        .toThrow();
    });
  });
});
