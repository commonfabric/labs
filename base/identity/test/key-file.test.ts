import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";
import { MLDSA65_SEED_LABEL, readKeyFile, toKeyFile } from "../src/key-file.ts";

const SEED = new Uint8Array(32).fill(3);
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const file = (value: string) => new TextEncoder().encode(value);
const BEGIN = `-----BEGIN ${MLDSA65_SEED_LABEL}-----`;
const END = `-----END ${MLDSA65_SEED_LABEL}-----`;

describe("key-file", () => {
  describe("toKeyFile()", () => {
    it("writes the seed as padded base64 between the two marker lines", () => {
      expect(text(toKeyFile(SEED)).split("\n")).toEqual([
        BEGIN,
        "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=",
        END,
      ]);
    });
  });

  describe("readKeyFile()", () => {
    it("returns the seed toKeyFile() wrote, with whitespace around the block or inside its body", () => {
      expect(readKeyFile(toKeyFile(SEED))).toEqual(SEED);
      const spaced =
        `\n  ${BEGIN}\nAwMDAwMDAwMDAwMDAwMD\n AwMDAwMDAwMDAwMDAwMDAwM=\n${END}\n\n`;
      expect(readKeyFile(file(spaced))).toEqual(SEED);
    });

    it("throws for text around the block, a second block, or a block of another label", () => {
      const block = text(toKeyFile(SEED));
      for (
        const input of [
          `note\n${block}`,
          `${block}\n${block}`,
          block.replaceAll(MLDSA65_SEED_LABEL, "PRIVATE KEY"),
          "",
        ]
      ) {
        expect(() => readKeyFile(file(input))).toThrow(
          `A key file is one ${MLDSA65_SEED_LABEL} block and nothing else.`,
        );
      }
    });

    it("throws for a body that is not padded base64, or not 32 bytes", () => {
      expect(() =>
        readKeyFile(
          file(`${BEGIN}\nAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM\n${END}`),
        )
      ).toThrow("The PEM body is not padded base64.");
      expect(() => readKeyFile(toKeyFile(new Uint8Array(31)))).toThrow(
        "An ML-DSA-65 seed is 32 bytes; this one is 31.",
      );
    });
  });
});
