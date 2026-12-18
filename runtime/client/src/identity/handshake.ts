/** The proof of possession that an `open` carries (CONN-8). */

import type { Bytes } from "../protocol/binary.ts";
import { coseSign1, coseToBeSigned } from "../protocol/cose.ts";
import type { SigningKey } from "./principal.ts";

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
    ...utf8.encode("cf-row/open\0"),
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
