import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import {
  coseSign1,
  coseToBeSigned,
  readCoseSign1,
} from "../../src/protocol/cose.ts";

const utf8 = new TextEncoder();
const signature = new Uint8Array(3309).fill(7);
const message = coseSign1(signature);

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
});
