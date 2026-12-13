/** Address and deployment checks shared by commands and journal replay. */

import {
  type Address,
  formatAddress,
  parseAddressLenient,
} from "@commonfabric/row-client/address";

import { parseDid } from "../../../row-client/src/identity/mod.ts";

/** Reads human input through the shared reader and requires a space DID. */
export function rowAddress(input: string, base?: Address) {
  let address;
  try {
    address = parseAddressLenient(input, base);
  } catch (cause) {
    throw new TypeError(
      "Invalid cf address. Use a space DID. Named spaces are unsupported.",
      { cause },
    );
  }
  if (!address.space) {
    throw new TypeError("Expected a space DID in the address");
  }
  return { ...address, space: address.space };
}

/** Parsed command target, including the deployment and space. */
export type RowAddress = ReturnType<typeof rowAddress>;

/** Returns the binary space identifier in the protocol's hex form. */
export function spaceId(address: RowAddress) {
  return parseDid(address.space)!.toHex();
}

/** Formats a permanent row in the selected space. */
export function rowName(
  base: RowAddress,
  id: string,
  tokens: readonly string[] = [],
) {
  return formatAddress({
    ...base,
    entity: { kind: "row", id: Uint8Array.fromHex(id) },
    tokens,
  });
}

/** An override can select cleartext transport only for local development. */
export function deployment(address: RowAddress, override?: string) {
  const { host, port } = address.authority;
  const authority = host + (port === null ? "" : `:${port}`);
  const origin = new URL(override ?? "https://" + authority);
  if (
    origin.host !== authority || origin.username || origin.password ||
    origin.search || origin.hash || origin.pathname !== "/" ||
    (origin.protocol !== "https:" &&
      !(origin.protocol === "http:" &&
        ["127.0.0.1", "[::1]", "localhost"].includes(host)))
  ) {
    throw new TypeError(
      "Expected an HTTPS origin matching the address, or HTTP on loopback",
    );
  }
  return origin.origin;
}
