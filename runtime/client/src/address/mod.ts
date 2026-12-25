/** Canonical addresses for the runtime (ADDR-1 through ADDR-13). */

import { parseDid } from "../identity/mod.ts";

/** Deployment location with brackets retained on IP literals. */
export interface Authority {
  /** Canonical registered name or IP literal. */
  readonly host: string;

  /** Nondefault port, or `null` for TLS on port 443. */
  readonly port: number | null;
}

/** Row identifier, name resolved in the space, or reserved instance. */
export type Entity =
  | { readonly kind: "row"; readonly id: Uint8Array }
  | { readonly kind: "name"; readonly name: string }
  | { readonly kind: "spaceInstance" }
  | { readonly kind: "root" };

/** Address parts with decoded export or field names and indexes. */
export interface Address {
  /** Location of the deployment. */
  readonly authority: Authority;

  /** Canonical peer DID, or `null` for a deployment. */
  readonly space: string | null;

  /** Designation within the space, if present. */
  readonly entity: Entity | null;

  /** Path within the entity, in traversal order. */
  readonly tokens: readonly string[];
}

const limit = 2048;

function refuse(): never {
  throw new TypeError("not an address");
}

/** Decodes one component, reporting malformed escapes and invalid UTF-8 alike. */
function decode(text: string): string {
  try {
    return decodeURIComponent(text);
  } catch (error) {
    if (error instanceof URIError) refuse();
    throw error;
  }
}

/** Escapes everything outside the RFC 3986 unreserved alphabet. */
function encode(text: string): string {
  return encodeURIComponent(text).replace(
    /[!'()*]/g,
    (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase(),
  );
}

/** Normalizes an RFC 3986 host without applying URL path or port defaults. */
function normalizeHost(host: string): string {
  if (/^\[v[\da-f]+\.[a-z\d._~!$&'()*+,;=:\-]+\]$/i.test(host)) {
    return host.toLowerCase();
  }
  if (/^\[[\da-f:.]+\]$/i.test(host)) {
    return URL.parse("cf://" + host)?.hostname ?? refuse();
  }
  if (!/^[a-zA-Z\d._~!$&'()*+,;=%-]+$/.test(host)) refuse();
  return decode(host).replace(/[A-Z]/g, (c) => c.toLowerCase())
    .replace(/[^a-z\d._~!$&'()*+,;=-]+/g, encode);
}

/** Reads an authority without user information and omits the default TLS port. */
function parseAuthority(text: string): Authority {
  const match = /^(\[[^\]]+\]|[^:]+)(?::(\d+))?$/.exec(text);
  if (!match) refuse();
  const host = normalizeHost(match[1]);
  const port = match[2] === undefined ? 443 : Number(match[2]);
  if (port < 1 || port > 65535) refuse();
  return { host, port: port === 443 ? null : port };
}

function validName(text: string): boolean {
  return text.length <= 80 && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(text);
}

/** Reads only the entity forms defined by ADDR-2. */
function parseEntity(text: string): Entity {
  if (text === "~space") return { kind: "spaceInstance" };
  if (text === "~root") return { kind: "root" };
  if (/^cfrow1:[0-9a-f]{64}$/.test(text)) {
    return { kind: "row", id: Uint8Array.fromHex(text.slice(7)) };
  }
  if (validName(text)) return { kind: "name", name: text };
  return refuse();
}

/** Writes an identifier without resolving any name in the space. */
function formatEntity(entity: Entity): string {
  switch (entity.kind) {
    case "root":
      return "~root";
    case "spaceInstance":
      return "~space";
    case "name":
      if (!validName(entity.name)) refuse();
      return entity.name;
    case "row":
      if (entity.id.length !== 32) refuse();
      return "cfrow1:" + entity.id.toHex();
  }
}

/** Writes canonical ASCII, throwing for invalid parts or an oversize address. */
export function formatAddress(address: Address): string {
  const { authority: { host, port }, space, entity, tokens } = address;
  let output = "cf://" + normalizeHost(host);
  if (port !== null && port !== 443) {
    if (!Number.isInteger(port) || port < 1 || port > 65535) refuse();
    output += ":" + port;
  }
  if (space !== null) {
    if (!parseDid(space)) refuse();
    output += "/" + space;
  }
  if (entity !== null) {
    if (space === null) refuse();
    output += "/" + formatEntity(entity);
  }
  for (const token of tokens) {
    if (entity === null || !token || token === "." || token === "..") refuse();
    output += "/" + encode(token);
  }
  // Every non-ASCII byte is escaped, so each code unit counts as one byte.
  if (output.length > limit) refuse();
  return output;
}

/**
 * Encodes the complete address as one component, the form ADDR-21 gives a link
 * to another deployment.
 */
export function encodeAddressComponent(address: Address): string {
  return encode(formatAddress(address));
}

/**
 * Returns the path of a canonical address on a page that `host` serves. An
 * address in a space of that deployment is written without its authority, and
 * any other as one component (ADDR-21).
 */
export function rowPath(address: string, embed: boolean, host: string) {
  const target = encodeAddressComponent(parseAddressStrict(address));
  const own = "cf://" + host + "/";
  return (embed ? "/.embed/" : "/") +
    (address.startsWith(own) ? address.slice(own.length) : target);
}

/** Merges a relative path before decoding escaped slashes (RFC 3986 §5.2). */
function resolve(input: string, base?: Address): [Authority, string[]] {
  if (/[?#@]/.test(input) || input.startsWith("//")) refuse();
  if (/^cf:\/\//i.test(input)) {
    const [authority, ...segments] = input.slice(5).split("/");
    return [parseAuthority(authority), segments];
  }
  if (!base) refuse();
  if (input.startsWith("/")) return [base.authority, input.slice(1).split("/")];
  const segments = formatAddress(base).split("/").slice(3);
  if (input) {
    const relative = input.split("/");
    if (relative[0].includes(":")) refuse();
    segments.pop();
    return [base.authority, segments.concat(relative)];
  }
  return [base.authority, segments];
}

/** Resolves literal dot segments and decodes each remaining token exactly once. */
function parse(input: string, base?: Address): Address {
  const [authority, segments] = resolve(input, base);
  if (segments.at(-1) === "") segments.pop();
  const path: string[] = [];
  for (const segment of segments) {
    if (!segment) refuse();
    if (segment === ".") continue;
    if (segment === "..") {
      // A discarded segment must still have valid escapes and UTF-8.
      const removed = path.pop();
      if (removed !== undefined) {
        if (!/^[a-zA-Z\d._~%:-]+$/.test(removed)) refuse();
        decode(removed);
      }
    } else {
      path.push(segment);
    }
  }
  const [space = null, designation, ...fields] = path;
  const entity = designation === undefined ? null : parseEntity(designation);
  const tokens = fields.map((field) => {
    if (!/^[a-zA-Z\d._~%-]+$/.test(field)) refuse();
    return decode(field);
  });
  return { authority, space, entity, tokens };
}

/** Reads canonical storage and message addresses, throwing on any other form. */
export function parseAddressStrict(input: string): Address {
  if (input.length > limit) refuse();
  const address = parse(input);
  if (formatAddress(address) !== input) refuse();
  return address;
}

/** Reads typed input, throwing if it cannot resolve to a canonical address. */
export function parseAddressLenient(input: string, base?: Address): Address {
  const address = parse(input, base);
  formatAddress(address);
  return address;
}

/**
 * Reads the canonical address from the path of a page that `host` serves, in
 * either form of ADDR-21, and throws for any other path. A component can have
 * more characters escaped than `rowPath()` escapes, as a chat app or another
 * carrier of the link can do.
 */
export function readRowPath(pathname: string, host: string) {
  const embed = pathname.startsWith("/.embed/");
  const [first, designation, ...tokens] = pathname
    .slice(embed ? "/.embed/".length : 1).split("/").map(decode);
  if (first.startsWith("cf://")) {
    if (designation !== undefined) refuse();
    return { address: formatAddress(parseAddressStrict(first)), embed };
  }
  const address = formatAddress({
    authority: parseAuthority(host),
    space: first,
    entity: designation === undefined ? null : parseEntity(designation),
    tokens,
  });
  return { address, embed };
}
