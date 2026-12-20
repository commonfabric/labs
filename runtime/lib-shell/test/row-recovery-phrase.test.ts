import { expect } from "@std/expect";

import {
  generateRecoveryPhrase,
  readKeyFile,
  recoveryPhraseFromSeed,
  signingKeyFromRecoveryPhrase,
  signingKeyFromSeed,
} from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import vectors from "../../core/identity/tests/vectors/recovery-phrases.json" with {
  type: "json",
};

const seedOf = (hex: string) => Uint8Array.fromHex(hex);

describe("recovery-phrase", () => {
  it("encodes and decodes the vectors the Rust identity crate also reads", () => {
    expect(vectors.encodings.length).toBeGreaterThanOrEqual(6);
    for (const { seed, phrase, did } of vectors.encodings) {
      expect(recoveryPhraseFromSeed(seedOf(seed))).toBe(phrase);
      expect(signingKeyFromRecoveryPhrase(phrase).did).toBe(did);
      expect(signingKeyFromSeed(seedOf(seed)).did).toBe(did);
    }
    for (const { phrase, seed } of vectors.accepted) {
      expect(signingKeyFromRecoveryPhrase(phrase).did).toBe(
        signingKeyFromSeed(seedOf(seed)).did,
      );
    }
    for (const { phrase, reason } of vectors.refused) {
      expect(() => signingKeyFromRecoveryPhrase(phrase)).toThrow(
        reason === "word-count"
          ? /^Enter all 24 recovery words\.$/
          : /^Invalid recovery phrase\. Check the words and their order\.$/,
      );
    }
  });

  it("returns the English BIP39 vector for 256 zero bits", () => {
    expect(recoveryPhraseFromSeed(new Uint8Array(32))).toBe(
      "abandon ".repeat(23) + "art",
    );
  });

  it("derives identical principals and deterministic proofs from files, links and words", async () => {
    const seed = Uint8Array.from({ length: 32 }, (_, i) => i);
    const file = await readKeyFile(new File([seed], "identity.key"));
    const phrase = recoveryPhraseFromSeed(seed);
    const words = phrase.split(" ");
    expect(words).toHaveLength(24);
    words[1] = words[1].toUpperCase();
    const recovered = signingKeyFromRecoveryPhrase(
      "  " + words.join("   \n") + "\t",
    );
    const linked = signingKeyFromSeed(seed);
    expect(seed).toEqual(new Uint8Array(32));
    const message = Uint8Array.of(1, 2, 3);
    const proof = file.sign(message, true);
    for (const key of [linked, recovered]) {
      expect(key.did).toBe(file.did);
      expect(key.sign(message, true)).toEqual(proof);
    }
  });

  it("generates distinct 24-word phrases that recover the displayed identities", () => {
    const first = generateRecoveryPhrase();
    const second = generateRecoveryPhrase();
    expect(first.did).not.toBe(second.did);
    for (const { phrase, did } of [first, second]) {
      expect(phrase.split(" ")).toHaveLength(24);
      expect(signingKeyFromRecoveryPhrase(phrase).did).toBe(did);
    }
  });

  it("reports the required word count even for a valid shorter phrase", () => {
    for (
      const phrase of [
        "",
        "abandon ".repeat(11) + "about",
        "abandon ".repeat(23),
      ]
    ) {
      expect(() => signingKeyFromRecoveryPhrase(phrase)).toThrow("24");
    }
  });

  it("reports invalid words and checksums without quoting the input", () => {
    for (const last of ["unknownword", "abandon"]) {
      expect(() => signingKeyFromRecoveryPhrase("abandon ".repeat(23) + last))
        .toThrow(
          /^Invalid recovery phrase\. Check the words and their order\.$/,
        );
    }
  });

  it("clears invalid signing input and refuses to encode a shorter seed", () => {
    for (const length of [16, 31, 33]) {
      const seed = new Uint8Array(length).fill(1);
      expect(() => recoveryPhraseFromSeed(seed)).toThrow("32-byte");
      expect(() => signingKeyFromSeed(seed)).toThrow("32-byte");
      expect(seed).toEqual(new Uint8Array(length));
    }
  });
});
