import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import earlier from "../../../core/identity/tests/vectors/earlier-releases.json" with {
  type: "json",
};
import current from "../../../core/identity/tests/vectors/releases.json" with {
  type: "json",
};
import {
  decodeDelegation,
  decodeStatement,
  decodeStoredDelegation,
  decodeStoredStatement,
  encodeDelegation,
  encodeDetachedDelegation,
  encodeStatement,
  type SignedStatement,
  statementDigest,
  verifyDelegation,
  verifyStatement,
} from "../../src/identity/mod.ts";

/** The statements a server of the earlier version stored, as it served them. */
const records = earlier.records.map((record) => ({
  bytes: Uint8Array.fromHex(record.bytes),
  recordedAtMs: BigInt(record.recordedAtMs),
}));

/** Returns the stored statements, read in order. */
function stored() {
  return records.map((record) => decodeStoredStatement(record.bytes));
}

/** Returns the delegation that the third statement carries. */
function carried() {
  const statement = stored()[2].statement;
  if (!("action" in statement)) throw new Error("Expected a publication");
  return statement.chain[0];
}

describe("records of the earlier version", () => {
  describe("decodeStoredStatement()", () => {
    it("returns each statement marked as one of the earlier version", () => {
      expect(stored().map((signed) => signed.earlier)).toEqual([
        true,
        true,
        true,
      ]);
    });

    it("returns the three releases of one lineage, numbered in order", () => {
      const numbers = stored().map((signed) => signed.statement.number);

      expect(numbers).toEqual([1n, 2n, 3n]);
    });

    it("returns a statement that encodes to the bytes it was read from", () => {
      for (const { bytes } of records) {
        expect(encodeStatement(decodeStoredStatement(bytes))).toEqual(bytes);
      }
    });

    it("returns an earlier statement of nearly two hundred thousand bytes", () => {
      const [first] = stored();
      if (
        !("action" in first.statement) ||
        first.statement.action.kind !== "release"
      ) throw new Error("Expected a release");
      // Six thousand subplans, each a distinct digest.
      const subplans = Array.from({ length: 6000 }, (_, index) => {
        const digest = new Uint8Array(32);
        new DataView(digest.buffer).setUint32(0, index);
        return digest;
      });
      const large = {
        ...first,
        statement: {
          ...first.statement,
          action: { ...first.statement.action, subplans },
        },
      };
      const bytes = encodeStatement(large);

      expect(bytes.length).toBeGreaterThan(190_000);
      expect(encodeStatement(decodeStoredStatement(bytes))).toEqual(bytes);
    });

    it("returns a statement in the current form without the mark", () => {
      const bytes = Uint8Array.fromHex(current.records.first.bytes);

      expect(decodeStoredStatement(bytes)).toEqual(decodeStatement(bytes));
      expect(decodeStoredStatement(bytes).earlier).toBeUndefined();
    });

    it("throws given a statement cut short", () => {
      const bytes = records[0].bytes;

      expect(() => decodeStoredStatement(bytes.subarray(0, bytes.length - 1)))
        .toThrow();
    });
  });

  describe("decodeStatement()", () => {
    it("throws given a statement of the earlier version", () => {
      expect(() => decodeStatement(records[0].bytes)).toThrow(TypeError);
    });
  });

  describe("verifyStatement()", () => {
    it("returns true for each statement over the one before it", () => {
      let previous: SignedStatement | undefined;
      for (const { bytes, recordedAtMs } of records) {
        const signed = decodeStoredStatement(bytes);

        expect(
          verifyStatement(signed, previous, earlier.publisher, recordedAtMs),
        ).toBe(true);
        previous = signed;
      }
    });

    it("throws given a statement whose signature has changed", () => {
      const bytes = records[0].bytes.slice();
      bytes[bytes.length - 1] ^= 1;
      const signed = decodeStoredStatement(bytes);

      expect(() =>
        verifyStatement(
          signed,
          undefined,
          earlier.publisher,
          records[0].recordedAtMs,
        )
      ).toThrow(TypeError);
    });

    it("throws given the earlier signature beside the mark of the current form", () => {
      const { earlier: _, ...unmarked } = stored()[0];

      expect(() =>
        verifyStatement(
          unmarked,
          undefined,
          earlier.publisher,
          records[0].recordedAtMs,
        )
      ).toThrow(TypeError);
    });

    it("throws given a second statement over another first one", () => {
      const [, second] = stored();
      const other = decodeStatement(
        Uint8Array.fromHex(current.records.first.bytes),
      );

      expect(() =>
        verifyStatement(
          second,
          other,
          earlier.publisher,
          records[1].recordedAtMs,
        )
      ).toThrow(TypeError);
    });
  });

  describe("statementDigest()", () => {
    it("returns the digest that the next statement names as its previous one", () => {
      const [first, second] = stored();

      expect("action" in second.statement && second.statement.previous)
        .toEqual(statementDigest(first));
    });
  });

  describe("decodeStoredDelegation()", () => {
    it("returns the delegation an earlier statement carries, marked as earlier", () => {
      const link = carried();

      expect(link.earlier).toBe(true);
      expect(link.issuer).toBe(earlier.publisher);
    });

    it("returns a delegation that encodes to the bytes it was read from", () => {
      const bytes = encodeDelegation(carried());

      expect(encodeDelegation(decodeStoredDelegation(bytes))).toEqual(bytes);
    });
  });

  describe("decodeDelegation()", () => {
    it("throws given a delegation of the earlier version", () => {
      const bytes = encodeDelegation(carried());

      expect(() => decodeDelegation(bytes)).toThrow(TypeError);
    });
  });

  describe("verifyDelegation()", () => {
    it("returns true for an earlier delegation at the time its statement was recorded", () => {
      expect(verifyDelegation(carried(), records[2].recordedAtMs)).toBe(true);
    });

    it("returns false for an earlier delegation whose signature has changed", () => {
      const link = carried();
      const signature = link.signature.slice();
      signature[0] ^= 1;

      expect(
        verifyDelegation({ ...link, signature }, records[2].recordedAtMs),
      ).toBe(false);
    });
  });

  describe("encodeDetachedDelegation()", () => {
    it("throws given a delegation of the earlier version, which no `open` carries", () => {
      expect(() => encodeDetachedDelegation(carried())).toThrow(TypeError);
    });
  });
});
