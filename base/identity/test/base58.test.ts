// Flat `test()` cases: this package's tests also run in a browser through
// `deno-web-test`, where `describe()` is not available.

import { expect } from "@std/expect";
import { base58btc } from "multiformats/bases/base58";

import { test } from "@commonfabric/test-support/test";
import { encodeBase58btc } from "../src/principals/base58.ts";

test("encodeBase58btc() returns the digits of a known value", () => {
  expect(encodeBase58btc(new TextEncoder().encode("Hello World!"))).toBe(
    "2NEpo7TZRRrLZSi2U",
  );
});

test("encodeBase58btc() returns a `1` for each leading zero byte, and nothing else for zeros alone", () => {
  expect(encodeBase58btc(new Uint8Array())).toBe("");
  expect(encodeBase58btc(new Uint8Array(3))).toBe("111");
  expect(encodeBase58btc(Uint8Array.of(0, 0, 1))).toBe("112");
});

test("encodeBase58btc() returns what multiformats returns for inputs of every size up to an ML-DSA-65 key's", () => {
  // Sizes either side of each power of 58^9 the split works with, and a
  // tagged ML-DSA-65 key's 1,954 bytes, each with and without leading
  // zero bytes and with the most significant digits at their largest.
  for (const size of [1, 6, 7, 8, 14, 27, 28, 54, 55, 110, 220, 1954]) {
    const random = crypto.getRandomValues(new Uint8Array(size));
    const zeroLed = random.slice();
    zeroLed[0] = 0;
    const largest = new Uint8Array(size).fill(0xff);
    for (const bytes of [random, zeroLed, largest]) {
      expect({ size, encoded: `z${encodeBase58btc(bytes)}` }).toEqual({
        size,
        encoded: base58btc.encode(bytes),
      });
    }
  }
});

test("encodeBase58btc() matches multiformats for large and small views of the same buffer", () => {
  const buffer = new Uint8Array(8193).fill(0xff);
  buffer[1] = 0;
  for (const size of [4096, 8192, 34]) {
    const bytes = buffer.subarray(1, 1 + size);
    expect(`z${encodeBase58btc(bytes)}`).toBe(base58btc.encode(bytes));
  }
});

test("encodeBase58btc() returns different digits for inputs that differ in one bit", () => {
  const bytes = crypto.getRandomValues(new Uint8Array(1954));
  const changed = bytes.slice();
  changed[1953] ^= 1;
  expect(encodeBase58btc(changed)).not.toBe(encodeBase58btc(bytes));
});
