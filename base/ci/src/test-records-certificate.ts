/**
 * The key pair a machine makes for itself to report test records with. The
 * private half stays on the machine; the public half goes to the minting
 * workflow as a self-signed X.509 certificate, the one form in which
 * Google Cloud takes a service account's public key.
 *
 * `node:crypto` makes the keys and the signature but no certificate, so this
 * module writes the certificate's DER encoding (RFC 5280, section 4.1).
 */

import { encodeBase64 } from "@std/encoding/base64";
import { decodeHex } from "@std/encoding/hex";
// deno-lint-ignore no-external-import
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import
import {
  createHash,
  generateKeyPairSync,
  randomBytes,
  sign,
} from "node:crypto";
import { der } from "@commonfabric/test-support/records";

export interface MachineKey {
  /** The private half, as a PKCS#8 PEM file holds it. */
  readonly privateKeyPem: string;

  /** The certificate of the public half, in DER. */
  readonly certificate: Uint8Array;
}

const SEQUENCE = 0x30;

/** The version number of an X.509 v3 certificate, under its explicit tag. */
const VERSION_3 = decodeHex("a003020102");

/** The algorithm identifier of sha256WithRSAEncryption. */
const SHA256_WITH_RSA = decodeHex("300d06092a864886f70d01010b0500");

/** The object identifier of commonName. */
const COMMON_NAME = decodeHex("0603550403");

/**
 * A moment as a certificate's validity holds it: with two digits for the
 * year through 2049, as RFC 5280 requires, and with four after that.
 */
function derTime(date: Date): Uint8Array {
  const text = `${date.toISOString().slice(0, 19).replace(/[-:T]/g, "")}Z`;
  return date.getUTCFullYear() < 2050
    ? der(0x17, Buffer.from(text.slice(2)))
    : der(0x18, Buffer.from(text));
}

/**
 * Makes a key pair, and a certificate of its public half that names `name`
 * and does not expire.
 */
export function makeMachineKey(name: string, now = new Date()): MachineKey {
  const { privateKey, publicKey } = generateKeyPairSync("rsa", {
    modulusLength: 2048,
    publicKeyEncoding: { type: "spki", format: "der" },
    privateKeyEncoding: { type: "pkcs8", format: "pem" },
  });
  const commonName = der(0x0c, Buffer.from(name));
  const holder = der(
    SEQUENCE,
    der(0x31, der(SEQUENCE, COMMON_NAME, commonName)),
  );
  const signed = der(
    SEQUENCE,
    VERSION_3,
    // A leading 1 keeps the serial number positive and of a fixed length.
    der(0x02, Buffer.from([1]), randomBytes(15)),
    SHA256_WITH_RSA,
    holder,
    // RFC 5280 gives a certificate that does not expire this end.
    der(SEQUENCE, derTime(now), derTime(new Date("9999-12-31T23:59:59Z"))),
    holder,
    publicKey,
  );
  const signature = der(
    0x03,
    Buffer.from([0]),
    sign("sha256", signed, privateKey),
  );
  return {
    privateKeyPem: privateKey,
    certificate: der(SEQUENCE, signed, SHA256_WITH_RSA, signature),
  };
}

/** A certificate in PEM, lines of 64 characters, as the workflow uploads it. */
export function pemOf(certificate: Uint8Array): string {
  const lines = encodeBase64(certificate).match(/.{1,64}/g) ?? [];
  return `-----BEGIN CERTIFICATE-----\n${lines.join("\n")}\n` +
    "-----END CERTIFICATE-----\n";
}

/**
 * The id Google gives a key uploaded as `pemOf(certificate)`: the SHA-1 of
 * that text, in hex.
 */
export function keyIdOf(certificate: Uint8Array): string {
  return createHash("sha1").update(pemOf(certificate)).digest("hex");
}
