// Flat `test()` cases: this package's tests also run in a browser through
// `deno-web-test`, where `describe()` is not available.

import { expect } from "@std/expect";

import { test } from "@commonfabric/test-support/test";
import { ed25519RawToPkcs8 } from "../src/ed25519/utils.ts";
import { Identity } from "../src/identity.ts";
import {
  MLDSA65_SEED_LABEL,
  PKCS8_LABEL,
  readKeyFile,
  toPEM,
} from "../src/key-file.ts";

const SEED = new Uint8Array(32).fill(3);

//
// PEM
//

/** A PKCS8 key file whose body carries the multibase prefix `M`. */
const MULTIBASE_PEM = `-----BEGIN PRIVATE KEY-----
MMC4CAQAwBQYDK2VwBCIEICWSvx4QOW+mogjWSsjInQaPpmjErsDBqf2ZOoK+Y4IO
-----END PRIVATE KEY-----`;
const MULTIBASE_PEM_DID =
  "did:key:z6MkspRA3aXp7T1GmTo92Q33EV33oJSNDzaoKkFUV5WkW9NC";

test("toPEM() writes padded base64 that a standard decoder reads, in lines of 64 characters", () => {
  const pkcs8 = ed25519RawToPkcs8(SEED);
  const lines = new TextDecoder().decode(toPEM(PKCS8_LABEL, pkcs8)).split("\n");

  expect(lines).toEqual([
    "-----BEGIN PRIVATE KEY-----",
    "MC4CAQAwBQYDK2VwBCIEIAMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMD",
    "-----END PRIVATE KEY-----",
  ]);
  expect(Uint8Array.from(atob(lines[1]), (c) => c.charCodeAt(0))).toEqual(
    pkcs8,
  );

  const long = new Uint8Array(100).map((_, i) => i);
  const longLines = new TextDecoder().decode(toPEM(PKCS8_LABEL, long)).split(
    "\n",
  );
  expect(longLines.map((line) => line.length)).toEqual([27, 64, 64, 8, 25]);
  expect(longLines[3].endsWith("==")).toBe(true);
  expect(readKeyFile(toPEM(PKCS8_LABEL, long)).pkcs8).toEqual(long);

  const empty = new Uint8Array();
  expect(new TextDecoder().decode(toPEM(PKCS8_LABEL, empty))).toBe(
    "-----BEGIN PRIVATE KEY-----\n-----END PRIVATE KEY-----",
  );
  expect(readKeyFile(toPEM(PKCS8_LABEL, empty)).pkcs8).toEqual(empty);
});

test("readKeyFile() reads a body with the multibase prefix `M` as the same bytes as one without", async () => {
  const standard = MULTIBASE_PEM.replace("\nMMC4C", "\nMC4C");

  expect(readKeyFile(new TextEncoder().encode(standard))).toEqual(
    readKeyFile(new TextEncoder().encode(MULTIBASE_PEM)),
  );
  expect((await Identity.fromKeyFile(new TextEncoder().encode(standard))).did())
    .toBe(MULTIBASE_PEM_DID);
  expect(
    (await Identity.fromKeyFile(new TextEncoder().encode(MULTIBASE_PEM))).did(),
  ).toBe(MULTIBASE_PEM_DID);
});

test("readKeyFile() returns each block's body, ignoring text around them, and throws for input with no block", () => {
  const pkcs8 = ed25519RawToPkcs8(SEED);
  const pem = new TextDecoder().decode(toPEM(PKCS8_LABEL, pkcs8));
  const seedBlock = new TextDecoder().decode(
    toPEM(MLDSA65_SEED_LABEL, new Uint8Array(32).fill(9)),
  );
  const body = pem.split("\n")[1];

  expect(readKeyFile(new TextEncoder().encode(`Key:\n${pem}\n${seedBlock}\n`)))
    .toEqual({ pkcs8, mldsa65Seed: new Uint8Array(32).fill(9) });
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(`${seedBlock.replace("CQkJ", "CQ-J")}\n${pem}`),
    )
  ).toThrow("The PEM body is not padded base64.");
  expect(() => readKeyFile(new TextEncoder().encode(body))).toThrow(
    "The input holds no key-file PEM block.",
  );
  expect(() =>
    readKeyFile(new TextEncoder().encode(pem.replace("-----END", "----END")))
  ).toThrow("The input holds a PEM block that is not a key.");
});

test("readKeyFile() throws for a damaged block beside a good one, rather than reading the good one alone", () => {
  const pkcs8 = new TextDecoder().decode(
    toPEM(PKCS8_LABEL, ed25519RawToPkcs8(SEED)),
  );
  const seedBlock = new TextDecoder().decode(
    toPEM(MLDSA65_SEED_LABEL, SEED),
  );
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(
        `${pkcs8.replace("-----BEGIN", "-\u0000---BEGIN")}\n${seedBlock}`,
      ),
    )
  ).toThrow("The input holds a PEM block that is not a key.");
});

test("readKeyFile() throws for two blocks of one label", () => {
  const pem = new TextDecoder().decode(
    toPEM(PKCS8_LABEL, ed25519RawToPkcs8(SEED)),
  );
  expect(() => readKeyFile(new TextEncoder().encode(`${pem}\n${pem}`)))
    .toThrow("The input holds two PRIVATE KEY blocks.");
});

test("readKeyFile() throws for an ML-DSA-65 seed block before the PKCS#8 block, and reads them in order", () => {
  const pkcs8 = new TextDecoder().decode(
    toPEM(PKCS8_LABEL, ed25519RawToPkcs8(SEED)),
  );
  const seed = new TextDecoder().decode(toPEM(MLDSA65_SEED_LABEL, SEED));
  expect(() => readKeyFile(new TextEncoder().encode(`${seed}\n${pkcs8}`)))
    .toThrow("comes before the PRIVATE KEY block");
  expect(readKeyFile(new TextEncoder().encode(`${pkcs8}\n${seed}`)))
    .toEqual({ pkcs8: ed25519RawToPkcs8(SEED), mldsa65Seed: SEED });
});

test("readKeyFile() reads a block beside text that mentions BEGIN, and throws for a second BEGIN line", () => {
  const pkcs8 = new TextDecoder().decode(
    toPEM(PKCS8_LABEL, ed25519RawToPkcs8(SEED)),
  );
  expect(
    readKeyFile(new TextEncoder().encode(`BEGIN here.\n${pkcs8}\n`)).pkcs8,
  ).toEqual(ed25519RawToPkcs8(SEED));
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(`${pkcs8}\n-----BEGIN OTHER KEY-----\n`),
    )
  ).toThrow("not a key");
});

test("readKeyFile() throws for a body that is not padded base64, with or without the prefix", () => {
  const pem = new TextDecoder().decode(
    toPEM(PKCS8_LABEL, new Uint8Array([1, 2, 3, 4])),
  );
  expect(pem).toContain("\nAQIDBA==\n");

  for (
    const body of [
      "AAQIDBA==", // one extra character other than `M`
      "MAQ==IDBA", // the prefix, then `=` inside the body
      "AQ==IDBA", // `=` inside the body
      "AQIDBA", // no padding
      "AQIDBA=", // too little padding
      "AQID*A==", // a character outside the alphabet
    ]
  ) {
    expect(() =>
      readKeyFile(new TextEncoder().encode(pem.replace("AQIDBA==", body)))
    )
      .toThrow("The PEM body is not padded base64.");
  }
});

test("readKeyFile() reads an ML-DSA-65 seed block alone as an ML-DSA-65 seed", () => {
  const pem = toPEM(MLDSA65_SEED_LABEL, SEED);
  expect(new TextDecoder().decode(pem).split("\n")[0]).toBe(
    "-----BEGIN COMMONFABRIC ML-DSA-65 SEED-----",
  );
  expect(readKeyFile(pem)).toEqual({ mldsa65Seed: SEED });
});

test("readKeyFile() refuses a block whose closing label differs from its opening one", () => {
  const pem = new TextDecoder().decode(toPEM(MLDSA65_SEED_LABEL, SEED));
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(
        pem.replace("END COMMONFABRIC ML-DSA-65 SEED", "END PRIVATE KEY"),
      ),
    )
  ).toThrow("The input holds a PEM block that is not a key.");
});

test("readKeyFile() refuses empty or wrong-length ML-DSA-65 seed blocks", () => {
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(
        `-----BEGIN ${MLDSA65_SEED_LABEL}-----\n-----END ${MLDSA65_SEED_LABEL}-----\n`,
      ),
    )
  ).toThrow("An ML-DSA-65 seed is 32 bytes; this one is 0.");

  expect(() => readKeyFile(toPEM(MLDSA65_SEED_LABEL, new Uint8Array(16))))
    .toThrow("An ML-DSA-65 seed is 32 bytes; this one is 16.");
});

test("readKeyFile() refuses a valid block followed by a dangling END marker", () => {
  const pem = new TextDecoder().decode(toPEM(MLDSA65_SEED_LABEL, SEED));
  expect(() =>
    readKeyFile(
      new TextEncoder().encode(
        `${pem}-----END ${MLDSA65_SEED_LABEL}-----\n`,
      ),
    )
  ).toThrow("The input holds a PEM block that is not a key.");
});
