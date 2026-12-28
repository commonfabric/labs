/**
 * The signed statements of the handshake: the proof of possession that an
 * `open` carries (CONN-8), the `welcome` that answers it (CONN-9), and the
 * server's description (CONN-4).
 */

import { coseSign1, readCoseSign1 } from "@commonfabric/identity/cose";
import { verifyCose, verifySignature } from "@commonfabric/identity/principal";

import type { Bytes } from "../protocol/binary.ts";
import { joseToBeSigned, readJws } from "../protocol/jose.ts";
import { type SessionKey, type Signs, signWith } from "./device-key.ts";

const utf8 = new TextEncoder();

/**
 * Returns the statement an `open` signs: its purpose, the server's nonce, the
 * deployment's identifier, and the authority of the socket.
 */
export function openStatement(
  nonce: Bytes,
  identity: string,
  authority: string,
): Bytes {
  return Uint8Array.of(
    ...utf8.encode("cf-row/open-v2\0"),
    ...nonce,
    ...utf8.encode(identity + authority),
  );
}

/**
 * Signs the statement of an `open` that answers `challenge`.
 *
 * @returns The `COSE_Sign1` that the `open` carries as its signature.
 */
export function proveOpen<K extends SessionKey>(
  key: K,
  challenge: { nonce: Bytes; identity: string },
  authority: string,
): Signs<K, Bytes> {
  const statement = openStatement(
    challenge.nonce,
    challenge.identity,
    authority,
  );
  return signWith(key, statement, coseSign1);
}

/**
 * Returns the statement a `renew` signs: its purpose and the nonce of the
 * session's last `welcome` or `renewed`.
 */
export function renewStatement(nonce: Bytes): Bytes {
  return Uint8Array.of(...utf8.encode("cf-row/renew-v2\0"), ...nonce);
}

/**
 * Signs the statement of a `renew`.
 *
 * @returns The signature alone, which the `renew` carries.
 */
export function proveRenewal<K extends SessionKey>(
  key: K,
  nonce: Bytes,
): Signs<K, Bytes> {
  return signWith(key, renewStatement(nonce), (signature) => signature);
}

/**
 * Returns the statement a `welcome` signs: its purpose, the client's nonce,
 * and the session's principal.
 */
export function welcomeStatement(clientNonce: Bytes, principal: string): Bytes {
  return Uint8Array.of(
    ...utf8.encode("cf-row/welcome-v2\0"),
    ...clientNonce,
    ...utf8.encode(principal),
  );
}

/**
 * Checks the signature of a `welcome` with the deployment's key. A
 * connection's first `welcome` carries that key, and a client keeps it for
 * the later ones.
 *
 * @returns Whether `signature` is a `COSE_Sign1` over the statement, made by
 *   `serverKey`, and `serverKey` is the key `identity` is derived from.
 */
export function verifyWelcome(
  identity: string,
  clientNonce: Bytes,
  principal: string,
  serverKey: Bytes | undefined,
  signature: Bytes,
): boolean {
  if (serverKey === undefined) return false;
  let made;
  try {
    made = readCoseSign1(signature);
  } catch {
    return false;
  }
  return verifyCose(
    serverKey,
    welcomeStatement(clientNonce, principal),
    made,
  ) === identity;
}

/**
 * Returns the payload of a description's signature: its purpose, the
 * authority, and the description as JSON without the members of the
 * signature.
 */
export function descriptionStatement(
  authority: string,
  description: Record<string, unknown>,
): Bytes {
  return utf8.encode(
    "cf-row/description-v2\0" + authority + "\0" + JSON.stringify(description),
  );
}

/**
 * Verifies a server's description for `authority`. The description carries
 * its signature as the members of a JSON Web Signature that `jws()` writes:
 * `protected`, the deployment's key as the `jwk` of `header`, and
 * `signature`. The signature covers the other members.
 *
 * @returns The other members, or `undefined` where the signature does not
 *   verify or the key is not the one `identity` is derived from.
 */
export function verifyDescription(
  authority: string,
  body: unknown,
): Record<string, unknown> | undefined {
  if (typeof body !== "object" || body === null) return;
  const { protected: covered, header, signature, ...description } =
    body as Record<string, unknown>;
  let proof;
  try {
    proof = readJws({ protected: covered, header, signature });
  } catch {
    return;
  }
  const signer = verifySignature(
    proof.key,
    joseToBeSigned(descriptionStatement(authority, description)),
    proof.signature,
  );
  if (signer !== undefined && signer === description.identity) {
    return description;
  }
}
