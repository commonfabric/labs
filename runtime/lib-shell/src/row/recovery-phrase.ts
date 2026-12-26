/** English BIP39 encoding for the raw seed in a row identity file. */

// deno-lint-ignore no-external-import -- Use the BIP39 version the lock file pins.
import { entropyToMnemonic, mnemonicToEntropy } from "npm:@scure/bip39@^2.2.0";
// deno-lint-ignore no-external-import -- Use the matching English word list.
import { wordlist } from "npm:@scure/bip39@^2.2.0/wordlists/english.js";

import { didFromSeed, SigningKey } from "@commonfabric/identity/principal";

export { didFromSeed };

function checkSeed(seed: Uint8Array) {
  if (seed.length !== 32) throw new Error("Expected a 32-byte identity seed");
}

/** Encodes a caller-owned seed without changing its bytes. */
export function recoveryPhraseFromSeed(seed: Uint8Array) {
  checkSeed(seed);
  return entropyToMnemonic(seed, wordlist);
}

/** Consumes a temporary seed, clearing it even when derivation fails. */
export function signingKeyFromSeed(seed: Uint8Array) {
  const copy = new Uint8Array(32);
  try {
    checkSeed(seed);
    copy.set(seed);
    return new SigningKey(copy);
  } finally {
    copy.fill(0);
    seed.fill(0);
  }
}

/** Returns the same signer as the key file encoded by these 24 words. */
export function signingKeyFromRecoveryPhrase(phrase: string) {
  const words = phrase.trim().toLowerCase().split(/\s+/);
  if (words.length !== 24) throw new Error("Enter all 24 recovery words.");
  let seed: Uint8Array;
  try {
    seed = mnemonicToEntropy(words.join(" "), wordlist);
  } catch {
    throw new Error(
      "Invalid recovery phrase. Check the words and their order.",
    );
  }
  return signingKeyFromSeed(seed);
}

/** Creates a fresh recovery phrase and its public row identity. */
export function generateRecoveryPhrase() {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  try {
    return {
      phrase: recoveryPhraseFromSeed(seed),
      did: didFromSeed(seed),
    };
  } finally {
    seed.fill(0);
  }
}
