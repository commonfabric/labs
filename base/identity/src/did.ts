/**
 * The DID vocabulary the whole repository shares: the types, the one test that
 * decides whether a string is a DID, the one way to take a DID apart, and the
 * guard for a value that must not be one.
 *
 * A string is a DID when it starts with `did:`, compared exactly. `DID:key:z…`,
 * ` did:key:z…` and `xdid:key:z…` are not DIDs. Nothing else about the string
 * is consulted: the number of colons, the method name, and the
 * method-specific identifier are all free. A caller that needs a narrower
 * answer — a `did:key` in particular, or a space DID of a particular shape —
 * asks that question on top of these, and says so where it asks.
 *
 * One rule in one place is what keeps the same string from meaning different
 * things depending on the route it took to get somewhere. Several surfaces
 * accept either a space DID or a space name, so a name that passed for a DID
 * on one route and a name on another would address two different spaces.
 *
 * This module imports nothing, and `@commonfabric/identity/did` reaches it
 * without loading any key material.
 */

/** The prefix that makes a string a DID. */
export const DID_PREFIX = "did:";

/** The prefix of a DID whose method is `key`. */
export const DID_KEY_PREFIX = "did:key:";

/** Any decentralized identifier. */
export type DID = `did:${string}`;

/** A decentralized identifier whose method is `key`. */
export type DIDKey = `did:key:${string}`;

/** The prefix of a DID whose method is `peer`, in its numeric algorithm 3. */
export const DID_PEER_3_PREFIX = "did:peer:3";

/** A decentralized identifier whose method is `peer`. */
export type DIDPeer = `did:peer:${string}`;

/**
 * The DID of a principal: an Ed25519 `did:key`, or the `did:peer:3` of an
 * ML-DSA-65 key (`docs/specs/hybrid-identity.md`). Whether a string is one is
 * decided by `isPrincipalDID` in `@commonfabric/identity`; the type only says
 * which methods may appear.
 */
export type PrincipalDID = DIDKey | DIDPeer;

/** Whether `input` is a DID: a string carrying the exact prefix `did:`. */
export function isDID(input: unknown): input is DID {
  return typeof input === "string" && input.startsWith(DID_PREFIX);
}

/**
 * The DID syntax of the W3C DID Core specification (section 3.1): a lowercase
 * method name, then a method-specific identifier of letters, digits, `.`, `-`,
 * `_`, percent-escapes, and `:` separators, not ending in `:`.
 */
const WELL_FORMED_DID =
  /^did:[a-z0-9]+:(?:[A-Za-z0-9._:-]|%[0-9A-Fa-f]{2})*(?:[A-Za-z0-9._-]|%[0-9A-Fa-f]{2})$/;

/**
 * The longest well-formed DID, in characters. Every principal's DID is under
 * 60.
 */
const MAX_WELL_FORMED_DID_LENGTH = 256;

/**
 * Whether `input` is a DID in DID Core syntax, at most 256 characters long.
 * {@link isDID} admits any string after `did:`, whitespace, parentheses, and
 * direction-override characters included; ask this instead where a DID is
 * shown to a person or read as the principal a claim names, so that no other
 * spelling of it passes for it.
 */
export function isWellFormedDID(input: unknown): input is DID {
  return typeof input === "string" &&
    input.length <= MAX_WELL_FORMED_DID_LENGTH && WELL_FORMED_DID.test(input);
}

/** Whether `input` is a DID whose method is `key`. */
export function isDIDKey(input: unknown): input is DIDKey {
  return typeof input === "string" && input.startsWith(DID_KEY_PREFIX);
}

/**
 * Whether `input` is a DID of a method a principal's DID has: `did:key`, or
 * `did:peer` in its numeric algorithm 3. Nothing after the method is decoded,
 * so a string of this shape may still name no principal; `isPrincipalDID` in
 * `@commonfabric/identity` decides that.
 */
export function hasPrincipalMethod(input: unknown): input is PrincipalDID {
  return isDIDKey(input) ||
    (typeof input === "string" && input.startsWith(DID_PEER_3_PREFIX));
}

/** A DID split into the parts that follow its prefix. */
export interface ParsedDID {
  /** The whole DID, as it was given. */
  did: DID;
  /**
   * The method name: the text between the `did:` prefix and the next colon,
   * or the whole remainder when no colon follows the prefix.
   */
  method: string;
  /**
   * The method-specific identifier: the text after the method's colon, and the
   * empty string when no colon follows the method.
   */
  id: string;
}

/**
 * Splits `input` into its method and its method-specific identifier, or
 * returns `undefined` when `input` is not a DID.
 */
export function parseDID(input: unknown): ParsedDID | undefined {
  if (!isDID(input)) return undefined;
  const rest = input.slice(DID_PREFIX.length);
  const colon = rest.indexOf(":");
  return colon === -1
    ? { did: input, method: rest, id: "" }
    : { did: input, method: rest.slice(0, colon), id: rest.slice(colon + 1) };
}

/**
 * Throws when `value` is a DID. `role` names what the value is for and opens
 * the message, so pass a noun phrase: `assertNotDID(name, "A space name")`.
 */
export function assertNotDID(value: string, role: string): void {
  if (isDID(value)) {
    throw new Error(
      `${role} must not be a DID. ${JSON.stringify(value)} starts with ` +
        `"${DID_PREFIX}", and DIDs are not accepted here.`,
    );
  }
}
