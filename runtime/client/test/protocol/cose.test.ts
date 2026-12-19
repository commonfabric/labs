import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  coseEvidence,
  coseKey,
  coseRecord,
  coseRecordLength,
  coseSign1,
  coseSign1With,
  coseSign1WithLength,
  coseToBeSigned,
  readCoseEvidence,
  readCoseKeyItem,
  readCoseRecord,
  readCoseSign1,
  readCoseSign1With,
} from "../../src/protocol/cose.ts";

const utf8 = new TextEncoder();
const signature = new Uint8Array(3309).fill(7);
const message = coseSign1(signature);
const key = new Uint8Array(1952).fill(9);
const hi = utf8.encode("hi");
const record = coseRecord(hi, signature, key);

/** Returns a record whose payload has `head` ahead of it. */
function withHead(head: number[], payload: Uint8Array) {
  return Uint8Array.of(
    ...Uint8Array.fromHex("d28444a1013830a0"),
    ...head,
    ...payload,
    ...Uint8Array.fromHex("590ced"),
    ...signature,
    ...Uint8Array.fromHex("5907a0"),
    ...key,
  );
}

/** Returns `message` with the byte at `index` replaced. */
function withByte(index: number, byte: number) {
  const bytes = message.slice();
  bytes[index] = byte;
  return bytes;
}

describe("cose", () => {
  describe("coseToBeSigned()", () => {
    it("returns the `Sig_structure` of `Signature1`, the algorithm -49 as the protected header, no external data and the payload", () => {
      expect(coseToBeSigned(utf8.encode("hi"))).toEqual(
        Uint8Array.of(
          0x84,
          0x6a,
          ...utf8.encode("Signature1"),
          0x44,
          0xa1,
          0x01,
          0x38,
          0x30,
          0x40,
          0x42,
          ...utf8.encode("hi"),
        ),
      );
    });

    it("returns a one-byte length ahead of a payload of 24 bytes or more", () => {
      const signed = coseToBeSigned(new Uint8Array(24));

      expect(signed.subarray(18, 20)).toEqual(Uint8Array.of(0x58, 24));
      expect(signed.length).toBe(44);
    });

    it("returns a two-byte length ahead of a payload of 256 bytes or more", () => {
      const signed = coseToBeSigned(new Uint8Array(300));

      expect(signed.subarray(18, 21)).toEqual(Uint8Array.of(0x59, 0x01, 0x2c));
      expect(signed.length).toBe(321);
    });

    it("returns a four-byte length ahead of a payload of 65,536 bytes or more", () => {
      const signed = coseToBeSigned(new Uint8Array(0x10000));

      expect(signed.subarray(18, 23)).toEqual(
        Uint8Array.of(0x5a, 0x00, 0x01, 0x00, 0x00),
      );
    });
  });

  describe("coseSign1()", () => {
    it("returns tag 18 over the protected header, an empty map, `nil` and the signature", () => {
      expect(message.subarray(0, 12)).toEqual(
        Uint8Array.fromHex("d28444a1013830a0f6590ced"),
      );
      expect(message.subarray(12)).toEqual(signature);
    });

    it("throws given a signature of another length", () => {
      expect(() => coseSign1(new Uint8Array(64))).toThrow(RangeError);
    });
  });

  describe("readCoseSign1()", () => {
    it("returns the signature that `coseSign1()` wrote", () => {
      expect(readCoseSign1(message)).toEqual(signature);
    });

    it("throws given a truncated structure", () => {
      for (const length of [0, 1, 2, 11, 12, message.length - 1]) {
        expect(() => readCoseSign1(message.subarray(0, length)))
          .toThrow(TypeError);
      }
    });

    it("throws given a byte after the structure", () => {
      expect(() => readCoseSign1(Uint8Array.of(...message, 0)))
        .toThrow(TypeError);
    });

    it("throws given a structure without the tag", () => {
      expect(() => readCoseSign1(message.subarray(1))).toThrow(TypeError);
    });

    it("throws given another algorithm", () => {
      expect(() => readCoseSign1(withByte(6, 0x2f))).toThrow(TypeError);
    });

    it("throws given an unprotected header that is not empty", () => {
      expect(() => readCoseSign1(withByte(7, 0xa1))).toThrow(TypeError);
    });

    it("throws given a payload that is present", () => {
      expect(() => readCoseSign1(withByte(8, 0x40))).toThrow(TypeError);
    });

    it("throws given a protected header that names a signer", () => {
      const kid = utf8.encode("did:example");
      const named = Uint8Array.of(
        ...Uint8Array.fromHex("d28451a201383004"),
        0x40 | kid.length,
        ...kid,
        ...Uint8Array.fromHex("a0f6590ced"),
        ...signature,
      );

      expect(() => readCoseSign1(named)).toThrow(TypeError);
    });
  });

  describe("coseSign1With()", () => {
    it("returns tag 18 over the protected header, an empty map, the payload and the signature", () => {
      const carried = coseSign1With(hi, signature);

      expect(carried.subarray(0, 14)).toEqual(
        Uint8Array.fromHex("d28444a1013830a0426869590ced"),
      );
      expect(carried.subarray(14)).toEqual(signature);
      expect(carried.length).toBe(coseSign1WithLength(2));
    });

    it("returns the shortest head ahead of a payload of each size", () => {
      const heads = new Map([
        [0, "40"],
        [23, "57"],
        [24, "5818"],
        [255, "58ff"],
        [256, "590100"],
        [0xffff, "59ffff"],
        [0x10000, "5a00010000"],
      ]);
      for (const [length, head] of heads) {
        const carried = coseSign1With(new Uint8Array(length), signature);

        expect(carried.subarray(8, 8 + head.length / 2).toHex()).toBe(head);
        expect(carried.length).toBe(coseSign1WithLength(length));
      }
    });

    it("throws given a signature of another length", () => {
      expect(() => coseSign1With(hi, new Uint8Array(64))).toThrow(RangeError);
    });
  });

  describe("readCoseSign1With()", () => {
    it("returns the payload, the signature and the bytes after the structure", () => {
      const read = readCoseSign1With(record);

      expect(read.payload).toEqual(hi);
      expect(read.signature).toEqual(signature);
      expect(read.rest).toEqual(record.subarray(coseSign1WithLength(2)));
    });

    it("returns a payload of each size that `coseSign1With()` wrote", () => {
      for (const length of new Set([0, 23, 24, 255, 256, 0xffff, 0x10000])) {
        const payload = new Uint8Array(length).fill(5);
        const read = readCoseSign1With(coseSign1With(payload, signature));

        expect(read.payload).toEqual(payload);
        expect(read.rest.length).toBe(0);
      }
    });

    it("throws given a length of 2 that is not in its shortest form", () => {
      expect(() => readCoseSign1With(withHead(Array.of(0x58, 2), hi)))
        .toThrow(TypeError);
      expect(() => readCoseSign1With(withHead(Array.of(0x59, 0, 2), hi)))
        .toThrow(TypeError);
      expect(() => readCoseSign1With(withHead(Array.of(0x5a, 0, 0, 0, 2), hi)))
        .toThrow(TypeError);
      expect(() =>
        readCoseSign1With(withHead(Array.of(0x5b, 0, 0, 0, 0, 0, 0, 0, 2), hi))
      ).toThrow(TypeError);
    });

    it("throws given a longer length that is not in its shortest form", () => {
      expect(() =>
        readCoseSign1With(withHead(Array.of(0x59, 0, 24), new Uint8Array(24)))
      ).toThrow(TypeError);
      expect(() =>
        readCoseSign1With(
          withHead(Array.of(0x5a, 0, 0, 1, 0), new Uint8Array(256)),
        )
      ).toThrow(TypeError);
    });

    it("throws given a payload of an indefinite length", () => {
      expect(() =>
        readCoseSign1With(
          withHead(Array.of(0x5f, 0x42), Uint8Array.of(...hi, 0xff)),
        )
      ).toThrow(TypeError);
    });

    it("throws given a payload that is a text string", () => {
      expect(() => readCoseSign1With(withHead(Array.of(0x62), hi)))
        .toThrow(TypeError);
    });

    it("throws given a payload that is detached", () => {
      expect(() => readCoseSign1With(message)).toThrow(TypeError);
    });

    it("throws given a truncated structure", () => {
      const carried = coseSign1With(hi, signature);
      for (const length of new Set([0, 1, 8, 9, 11, 14, carried.length - 1])) {
        expect(() => readCoseSign1With(carried.subarray(0, length)))
          .toThrow(TypeError);
      }
    });

    it("throws given an unprotected header that is not empty", () => {
      const named = record.slice();
      named.fill(0xa1, 7, 8);

      expect(() => readCoseSign1With(named)).toThrow(TypeError);
    });
  });

  describe("coseRecord()", () => {
    it("returns the structure that carries the payload, and then the key as a byte string", () => {
      const at = coseSign1WithLength(2);

      expect(record.subarray(0, at)).toEqual(coseSign1With(hi, signature));
      expect(record.subarray(at, at + 3)).toEqual(
        Uint8Array.fromHex("5907a0"),
      );
      expect(record.subarray(at + 3)).toEqual(key);
      expect(record.length).toBe(coseRecordLength(2));
    });

    it("throws given a key of another length", () => {
      expect(() => coseRecord(hi, signature, new Uint8Array(1951)))
        .toThrow(RangeError);
    });
  });

  describe("readCoseRecord()", () => {
    it("returns the payload, the signature and the key that `coseRecord()` wrote", () => {
      expect(readCoseRecord(record)).toEqual({ payload: hi, signature, key });
    });

    it("throws given a record without its key", () => {
      expect(() => readCoseRecord(coseSign1With(hi, signature)))
        .toThrow(TypeError);
    });

    it("throws given a key without the head of its byte string", () => {
      const at = coseSign1WithLength(2);

      expect(() =>
        readCoseRecord(
          Uint8Array.of(...record.subarray(0, at), ...record.subarray(at + 3)),
        )
      ).toThrow(TypeError);
    });

    it("throws given a byte after the key", () => {
      expect(() => readCoseRecord(Uint8Array.of(...record, 0)))
        .toThrow(TypeError);
    });
  });

  describe("coseEvidence()", () => {
    it("returns the structure with a detached payload, and then the key as a byte string", () => {
      const evidence = coseEvidence(signature, key);

      expect(evidence.subarray(0, message.length)).toEqual(message);
      expect(evidence.subarray(message.length)).toEqual(
        Uint8Array.of(...Uint8Array.fromHex("5907a0"), ...key),
      );
    });
  });

  describe("readCoseEvidence()", () => {
    it("returns the signature and the key that `coseEvidence()` wrote", () => {
      expect(readCoseEvidence(coseEvidence(signature, key)))
        .toEqual({ signature, key });
    });

    it("throws given a record that carries its payload", () => {
      expect(() => readCoseEvidence(record)).toThrow(TypeError);
    });

    it("throws given a truncated key", () => {
      const evidence = coseEvidence(signature, key);

      expect(() => readCoseEvidence(evidence.subarray(0, -1)))
        .toThrow(TypeError);
    });

    it("throws given a byte after the key", () => {
      const evidence = coseEvidence(signature, key);

      expect(() => readCoseEvidence(Uint8Array.of(...evidence, 0)))
        .toThrow(TypeError);
    });
  });

  describe("readCoseKeyItem()", () => {
    it("returns the key of the byte string that carries one", () => {
      expect(readCoseKeyItem(record.subarray(coseSign1WithLength(2))))
        .toEqual(key);
    });

    it("throws given a key with no head", () => {
      expect(() => readCoseKeyItem(key)).toThrow(TypeError);
    });
  });

  describe("coseKey()", () => {
    it("returns the key type `AKP`, the algorithm -49 and the public key, in that order", () => {
      const encoded = coseKey(key);

      expect(encoded.subarray(0, 10)).toEqual(
        Uint8Array.fromHex("a30107033830205907a0"),
      );
      expect(encoded.subarray(10)).toEqual(key);
    });

    it("throws given a key of another length", () => {
      expect(() => coseKey(new Uint8Array(32))).toThrow(RangeError);
    });
  });
});
