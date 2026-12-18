/**
 * The signed statements of the handshake: the proof of possession that an
 * `open` carries (CONN-8), the `welcome` that answers it (CONN-9), and the
 * server's description (CONN-4).
 */

import type { Bytes } from "../protocol/binary.ts";
import { coseSign1, coseToBeSigned } from "../protocol/cose.ts";
import { type SigningKey, verifySignature } from "./principal.ts";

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
export function proveOpen(
  key: SigningKey,
  challenge: { nonce: Bytes; identity: string },
  authority: string,
): Bytes {
  const statement = openStatement(
    challenge.nonce,
    challenge.identity,
    authority,
  );
  return coseSign1(key.signBare(coseToBeSigned(statement)));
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
export function proveRenewal(key: SigningKey, nonce: Bytes): Bytes {
  return key.signBare(renewStatement(nonce));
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
 * @returns Whether `serverKey` is the key `identity` is derived from and made
 *   `signature` over the statement.
 */
export function verifyWelcome(
  identity: string,
  clientNonce: Bytes,
  principal: string,
  serverKey: Bytes | undefined,
  signature: Bytes,
): boolean {
  return serverKey !== undefined &&
    verifySignature(
        serverKey,
        welcomeStatement(clientNonce, principal),
        signature,
      ) === identity;
}

/**
 * Verifies a server's description for `authority`. The description carries
 * the deployment's key as `key` and its signature as `signature`, and the
 * signature covers the other members.
 *
 * @returns The other members, or `undefined` where the signature does not
 *   verify or the key is not the one `identity` is derived from.
 */
export function verifyDescription(
  authority: string,
  body: unknown,
): Record<string, unknown> | undefined {
  if (typeof body !== "object" || body === null) return;
  const { key, signature, ...description } = body as Record<string, unknown>;
  if (
    typeof key !== "string" || typeof signature !== "string" ||
    !/^(?:[0-9a-f]{2})+$/.test(key) || !/^(?:[0-9a-f]{2})+$/.test(signature)
  ) return;
  const signer = verifySignature(
    Uint8Array.fromHex(key),
    utf8.encode(
      "cf-row/description-v2\0" + authority + "\0" +
        JSON.stringify(description),
    ),
    Uint8Array.fromHex(signature),
  );
  if (signer !== undefined && signer === description.identity) {
    return description;
  }
}
