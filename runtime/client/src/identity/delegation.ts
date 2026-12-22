/** Canonical signed statements shared with the Rust row identity library. */

import { utf8Compare } from "@commonfabric/text/utf8";

import {
  COSE_KEY_ITEM_LENGTH,
  coseRecord,
  coseRecordLength,
  coseSign1With,
  readCoseKeyItem,
  readCoseSign1With,
} from "@commonfabric/identity/cose";
import {
  parseDid,
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
  SigningKey,
  verifyCose,
  verifyEarlierSignature,
} from "@commonfabric/identity/principal";

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
} from "../protocol/binary.ts";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
/** The purpose of the signed bytes of a delegation that names its server. */
const delegationDomain = encoder.encode("cf-row/delegation-v3\0");

/**
 * The purpose of one that names none: a control statement, or a delegation
 * that a release statement or a store carries.
 */
const unboundDelegationDomain = encoder.encode("cf-row/delegation-v2\0");

/** The purpose of a delegation in the earlier version of the format. */
const earlierDelegationDomain = encoder.encode("cf-row/delegation\0");

/** Size of the key and the signature that end a record of that version. */
const earlierSuffixLength = PUBLIC_KEY_LENGTH + SIGNATURE_LENGTH;
const scopeDomain = encoder.encode("cf-row/scope\0");
const revocationDomain = encoder.encode("cf-row/revocation-v2\0");
const kinds = ["represents", "acts-for", "reads-for"] as const;
const roles = ["sender", "reader", "writer", "owner"] as const;

/** SPACE-10 order, from least to greatest authority. */
export type Role = typeof roles[number];

/** Finite sets are strictly increasing in byte order. */
export type Covered<T> = "all" | readonly T[];

/** Lineage and exported verb name. */
export type Verb = readonly [Bytes, string];

/** Conjunction of user DIDs. An empty conjunction admits public data only. */
export type LabelBound = readonly string[];

/** RULING-PENDING(IDENT-6) Upper bounds on a session or delegation. */
export interface Scope {
  /** Canonical space DIDs. */
  spaces: Covered<string>;

  /** Maximum role in each space. */
  role: Role;

  /** Permitted exports. */
  verbs: Covered<Verb>;

  /** Confidentiality ceiling, if present. */
  reads?: LabelBound;

  /** Permission to issue a child delegation. */
  further: boolean;

  /** Permission to reach the issuer's browser hosts, present only when granted. */
  browse?: true;
}

/** Full scope of a control statement. */
export const fullScope: Scope = Object.freeze({
  spaces: "all",
  role: "owner",
  verbs: "all",
  further: true,
});

/** Everything a key can do, browsing included: the bound a chain starts from. */
export const everythingScope: Scope = Object.freeze({
  ...fullScope,
  browse: true,
});

/** RULING-PENDING(IDENT-5) Times are Unix milliseconds. */
export interface Delegation {
  /** Random 16-byte identifier. */
  id: Bytes;

  /** Principal granting authority. */
  issuer: string;

  /** Key receiving authority. */
  delegate: string;

  /**
   * The one server that takes the delegation in a session. A control statement
   * names none. A record under the purpose `cf-row/delegation-v2` names none
   * either: it is read where a release statement or a store carries it, and
   * opens no session.
   */
  server?: string;

  /** Position in the chain or a separate `reads-for` grant. */
  kind: typeof kinds[number];

  /** Restrictions inherited by successors. */
  scope: Scope;

  /** Inclusive start time. */
  notBefore: bigint;

  /** Exclusive end time, absent only for control statements. */
  expires?: bigint;

  /** Issuer's public key, from which a verifier derives `issuer`. */
  issuerKey: Bytes;

  /** Signature alone, made with that key. */
  signature: Bytes;

  /**
   * Present on a record of the earlier version of the format, which a server
   * serves from its store: the statement under the earlier purpose, then the
   * key, then a signature made in the context of the issuer's identifier. No
   * client presents one.
   */
  earlier?: true;
}

/** RULING-PENDING(IDENT-18) Permanent denial in the issuer's home. */
export interface Revocation {
  /** Principal whose delegation ends. */
  issuer: string;

  /** One delegation ID or the DID of a delegate. */
  target: Bytes | string;

  /**
   * The signer's public key: the issuer's, or that of the delegate that signs
   * for it. The signature does not cover it.
   */
  key: Bytes;

  /** The signature alone. */
  signature: Bytes;
}

function requireValid(ok: boolean): asserts ok {
  if (!ok) throw new TypeError("Invalid delegation or revocation");
}

function fixed(bytes: Bytes, size: number) {
  requireValid(bytes instanceof Uint8Array && bytes.length === size);
  return bytes;
}

function did(value: string) {
  requireValid(parseDid(value) !== undefined);
  return value;
}

/** Checks the statement domain before interpreting any field. */
function reader(bytes: Bytes, domain: Bytes) {
  const r = new FrameReader(bytes, "payload");
  requireValid(domain.every((b) => b === r.u8()));
  return r;
}

/**
 * Returns the payload and the signature of a record's `COSE_Sign1`, and the
 * bytes after it, which hold the key where the record carries one.
 */
function open(bytes: Bytes) {
  try {
    return readCoseSign1With(bytes);
  } catch {
    throw new TypeError("Invalid delegation or revocation");
  }
}

/** Returns the key that ends a record. */
function endingKey(rest: Bytes) {
  requireValid(rest.length === COSE_KEY_ITEM_LENGTH);
  try {
    return readCoseKeyItem(rest);
  } catch {
    throw new TypeError("Invalid delegation or revocation");
  }
}

/** Compares raw lineage bytes first and UTF-8 export names second. */
function compareVerb(a: Verb, b: Verb) {
  for (let i = 0; i < 32; i++) {
    if (a[0][i] !== b[0][i]) return a[0][i] - b[0][i];
  }
  return utf8Compare(a[1], b[1]);
}

/** Refuses duplicate entries and alternate orderings of the same set. */
function sorted<T>(items: Covered<T>, compare: (a: T, b: T) => number) {
  if (items === "all") return;
  requireValid(Array.isArray(items));
  for (let i = 1; i < items.length; i++) {
    requireValid(compare(items[i - 1], items[i]) < 0);
  }
}

/** Encodes exactly the scope fields understood by this client. */
export function encodeScope(scope: Scope) {
  requireValid(
    Object.keys(scope).every((k) =>
      ["spaces", "role", "verbs", "reads", "further", "browse"].includes(k)
    ),
  );
  requireValid(scope.browse === undefined || scope.browse === true);
  const w = new FrameWriter("payload");
  w.bytes(scopeDomain);
  const writeDid = (id: string) => w.bytes(encoder.encode(did(id)));
  sorted(scope.spaces, utf8Compare);
  w.bool(scope.spaces !== "all");
  if (scope.spaces !== "all") w.list(scope.spaces, writeDid);
  w.u8(roles.indexOf(scope.role));
  sorted(scope.verbs, compareVerb);
  w.bool(scope.verbs !== "all");
  if (scope.verbs !== "all") {
    w.list(scope.verbs, (verb) => {
      requireValid(verb.length === 2);
      const [lineage, name] = verb;
      w.bytes(fixed(lineage, 32));
      const bytes = encoder.encode(name);
      requireValid(
        bytes.length > 0 && bytes.length <= 65536 &&
          decoder.decode(bytes) === name,
      );
      w.blob(bytes);
    });
  }
  w.bool(scope.reads !== undefined);
  if (scope.reads !== undefined) {
    sorted(scope.reads, utf8Compare);
    w.list(scope.reads, writeDid);
  }
  w.bool(scope.further);
  if (scope.browse) w.u8(1);
  return w.finish();
}

/** Reads a complete canonical scope, rejecting unknown parts. */
export function decodeScope(bytes: Bytes): Scope {
  const r = reader(bytes, scopeDomain);
  const readDid = () => did(decoder.decode(r.bytes(57)));
  const spaces = r.bool() ? r.list(readDid) : "all";
  const role = roles[r.u8()];
  const verbs = r.bool()
    ? r.list<Verb>(() => [r.bytes(32), decoder.decode(r.blob())])
    : "all";
  const reads = r.bool() ? r.list(readDid) : undefined;
  const further = r.bool();
  const browse = r.remaining > 0;
  if (browse) requireValid(r.u8() === 1);
  r.end();
  const scope: Scope = {
    spaces,
    role,
    verbs,
    reads,
    further,
    ...(browse ? { browse: true } : {}),
  };
  encodeScope(scope);
  return scope;
}

/** Checks inclusion by merging sorted lists. */
function within<T>(
  child: Covered<T>,
  parent: Covered<T>,
  compare: (a: T, b: T) => number,
) {
  if (parent === "all") return true;
  if (child === "all") return false;
  let i = 0;
  return child.every((item) => {
    while (i < parent.length && compare(parent[i], item) < 0) i++;
    return i < parent.length && compare(parent[i], item) === 0;
  });
}

/** RULING-PENDING(IDENT-7) Checks every dimension of two canonical scopes. */
export function scopeWithin(child: Scope, parent: Scope) {
  return roles.indexOf(child.role) <= roles.indexOf(parent.role) &&
    (!child.further || parent.further) &&
    (!child.browse || parent.browse === true) &&
    within(child.spaces, parent.spaces, utf8Compare) &&
    within(child.verbs, parent.verbs, compareVerb) &&
    within(child.reads ?? "all", parent.reads ?? "all", utf8Compare);
}

/** A statement before the proof is attached. */
type Unsigned = Omit<Delegation, "issuerKey" | "signature">;

/** RULING-PENDING(IDENT-11) Checks the sole perpetual form. */
export function isControl(link: Unsigned) {
  const s = link.scope;
  return link.kind === "represents" && link.expires === undefined &&
    link.server === undefined && s.role === "owner" && s.further &&
    s.spaces === "all" && s.verbs === "all" && s.reads === undefined &&
    s.browse === undefined;
}

/**
 * Whether a session on `server` may present the delegation (IDENT-30). A
 * reader of a signature made under the delegation does not ask: what was
 * signed stays valid on every server.
 */
export function holdsOn(link: Delegation, server: string) {
  return isControl(link) || link.server === server;
}

/** Checks the kind, role and lifetime on both signing and decoding. */
function validateDelegation(link: Unsigned) {
  requireValid(kinds.includes(link.kind));
  requireValid(link.kind !== "reads-for" || link.scope.role === "reader");
  requireValid(
    link.expires === undefined
      ? isControl(link)
      : link.expires > link.notBefore,
  );
}

/** Returns the bytes covered by the issuer's signature. */
export function delegationBytes(link: Unsigned) {
  requireValid(
    Object.keys(link).every((k) =>
      [
        "id",
        "issuer",
        "delegate",
        "server",
        "kind",
        "scope",
        "notBefore",
        "expires",
        "issuerKey",
        "signature",
        "earlier",
      ].includes(k)
    ),
  );
  validateDelegation(link);
  const w = new FrameWriter("payload");
  requireValid(!link.earlier || link.server === undefined);
  w.bytes(
    link.earlier
      ? earlierDelegationDomain
      : link.server === undefined
      ? unboundDelegationDomain
      : delegationDomain,
  );
  w.bytes(fixed(link.id, 16));
  w.bytes(encoder.encode(did(link.issuer)));
  w.bytes(encoder.encode(did(link.delegate)));
  if (link.server !== undefined) w.bytes(encoder.encode(did(link.server)));
  w.u8(kinds.indexOf(link.kind));
  w.blob(encodeScope(link.scope));
  w.u64(link.notBefore);
  w.bool(link.expires !== undefined);
  if (link.expires !== undefined) w.u64(link.expires);
  const bytes = w.finish();
  requireValid(
    (link.earlier
      ? bytes.length + earlierSuffixLength
      : coseRecordLength(bytes.length)) <= MAX_FRAME_BYTES,
  );
  return bytes;
}

/**
 * Writes the `COSE_Sign1` and then the issuer's key. A record of the earlier
 * version is written as it was read.
 */
export function encodeDelegation(link: Delegation) {
  const payload = delegationBytes(link);
  if (!link.earlier) return coseRecord(payload, link.signature, link.issuerKey);
  return earlierRecord(payload, link.issuerKey, link.signature);
}

/**
 * Writes a record of the earlier version of a format: the statement, then
 * the signer's key, then the signature.
 *
 * @throws {TypeError} If `key` or `signature` has another length than its
 *   kind has.
 */
export function earlierRecord(
  statement: Bytes,
  key: Bytes,
  signature: Bytes,
): Bytes {
  // Copy the parts. A statement can hold hundreds of thousands of bytes,
  // which is more than a call takes as separate arguments.
  const out = new Uint8Array(statement.length + earlierSuffixLength);
  out.set(statement);
  out.set(fixed(key, PUBLIC_KEY_LENGTH), statement.length);
  out.set(
    fixed(signature, SIGNATURE_LENGTH),
    statement.length + PUBLIC_KEY_LENGTH,
  );
  return out;
}

/**
 * Encodes for a reader that already holds the issuer's key: the
 * `COSE_Sign1` alone, with no key after it.
 *
 * @throws {TypeError} For a record of the earlier version, which has no
 *   such encoding.
 */
export function encodeDetachedDelegation(link: Delegation) {
  requireValid(!link.earlier);
  return coseSign1With(
    delegationBytes(link),
    fixed(link.signature, SIGNATURE_LENGTH),
  );
}

/**
 * Reads one complete signed statement in the current form, without granting
 * authority.
 */
export function decodeDelegation(bytes: Bytes): Delegation {
  return readDelegation(bytes);
}

/**
 * Reads a statement that a server serves from its store, in the current form
 * or in that of the earlier version.
 */
export function decodeStoredDelegation(bytes: Bytes): Delegation {
  return readDelegation(bytes, undefined, true);
}

/**
 * Reads what `encodeDetachedDelegation()` wrote. `keyOf` returns the key the
 * reader holds for an issuer.
 *
 * @throws {TypeError} When `keyOf` returns no key for the issuer.
 */
export function decodeDetachedDelegation(
  bytes: Bytes,
  keyOf: (issuer: string) => Bytes | undefined,
): Delegation {
  return readDelegation(bytes, keyOf);
}

function readDelegation(
  bytes: Bytes,
  keyOf?: (issuer: string) => Bytes | undefined,
  stored = false,
): Delegation {
  const earlier = stored &&
    earlierDelegationDomain.every((byte, index) => bytes[index] === byte);
  let parts;
  if (earlier) {
    const at = bytes.length - earlierSuffixLength;
    requireValid(at >= earlierDelegationDomain.length);
    parts = {
      payload: bytes.slice(0, at),
      signature: bytes.slice(at + PUBLIC_KEY_LENGTH),
      rest: bytes.slice(0, 0),
      key: bytes.slice(at, at + PUBLIC_KEY_LENGTH),
    };
  } else parts = { ...open(bytes), key: undefined };
  const { payload, signature, rest } = parts;
  const bound = !earlier &&
    delegationDomain.every((byte, index) => payload[index] === byte);
  const r = reader(
    payload,
    earlier
      ? earlierDelegationDomain
      : bound
      ? delegationDomain
      : unboundDelegationDomain,
  );
  const id = r.bytes(16);
  const issuer = did(decoder.decode(r.bytes(57)));
  const held = parts.key ?? keyOf?.(issuer);
  requireValid(
    earlier || !keyOf || (held !== undefined && rest.length === 0),
  );
  const link: Delegation = {
    id,
    issuer,
    delegate: did(decoder.decode(r.bytes(57))),
    ...(bound && { server: did(decoder.decode(r.bytes(57))) }),
    kind: kinds[r.u8()],
    scope: decodeScope(r.blob()),
    notBefore: r.u64(),
    expires: r.bool() ? r.u64() : undefined,
    signature,
    issuerKey: fixed(held ?? endingKey(rest), PUBLIC_KEY_LENGTH),
    ...(earlier && { earlier: true as const }),
  };
  requireValid(r.rest().length === 0);
  validateDelegation(link);
  return link;
}

/**
 * Splits an encoded delegation into the detached form and its issuer's key
 * without reading its fields.
 */
export function detachDelegation(bytes: Bytes) {
  const at = bytes.length - COSE_KEY_ITEM_LENGTH;
  requireValid(at >= SIGNATURE_LENGTH);
  return {
    statement: bytes.slice(0, at),
    issuerKey: endingKey(bytes.subarray(at)).slice(),
  };
}

/**
 * Issues a delegation without retaining the issuer's key. Only a control
 * statement leaves out `server`.
 * RULING-PENDING(IDENT-10) RULING-PENDING(IDENT-22)
 *
 * @throws {TypeError} When another delegation names no server.
 */
export function issueDelegation(
  key: SigningKey,
  fields: Omit<Unsigned, "issuer" | "id">,
): Delegation {
  const link = {
    ...fields,
    issuer: key.did,
    id: crypto.getRandomValues(new Uint8Array(16)),
  };
  requireValid(link.server !== undefined || isControl(link));
  return {
    ...link,
    issuerKey: key.publicKey,
    signature: key.signCose(delegationBytes(link)),
  };
}

/**
 * Issues and records a statement through the issuer's private home verb.
 * RULING-PENDING(IDENT-19) Only public statement bytes cross this boundary.
 */
export async function issueRecordedDelegation(
  key: SigningKey,
  fields: Omit<Unsigned, "issuer" | "id">,
  record: (statement: Bytes) => Promise<void>,
): Promise<Delegation> {
  const bytes = encodeDelegation(issueDelegation(key, fields));
  await record(bytes.slice());
  return decodeDelegation(bytes);
}

/**
 * RULING-PENDING(IDENT-11) Creates a profile and retains only its statement.
 * The controller supplies the private recording destination.
 */
export function createProfile(
  controller: string,
  notBefore: bigint,
  record: (statement: Bytes) => Promise<void>,
) {
  return issueRecordedDelegation(new SigningKey(), {
    delegate: controller,
    kind: "represents",
    scope: fullScope,
    notBefore,
  }, record);
}

/** RULING-PENDING(IDENT-8) Checks the signature and validity at use time. */
export function verifyDelegation(link: Delegation, time: bigint) {
  return link.notBefore <= time &&
    (link.expires === undefined || time < link.expires) &&
    // The key travels apart from the signed bytes, so it has to be the one
    // the issuer's identifier is derived from.
    (link.earlier
      ? verifyEarlierSignature(
        link.issuer,
        link.issuerKey,
        delegationBytes(link),
        link.signature,
      )
      : verifyCose(link.issuerKey, delegationBytes(link), link.signature) ===
        link.issuer);
}

/** Checks the expected profile and proof as well as the form. */
export function verifyControl(link: Delegation, profile: string, time: bigint) {
  return link.issuer === profile && isControl(link) &&
    verifyDelegation(link, time);
}

/** Returns the canonical revocation payload for signing. */
export function revocationBytes(
  statement: Omit<Revocation, "key" | "signature">,
) {
  requireValid(
    Object.keys(statement).every((k) =>
      ["issuer", "target", "key", "signature"].includes(k)
    ),
  );
  const w = new FrameWriter("payload");
  w.bytes(revocationDomain);
  w.bytes(encoder.encode(did(statement.issuer)));
  const target = statement.target;
  w.bool(typeof target === "string");
  w.bytes(
    typeof target === "string"
      ? encoder.encode(did(target))
      : fixed(target, 16),
  );
  return w.finish();
}

/** Signs a revocation as the issuer or its live representative (IDENT-7). */
export function signRevocation(
  key: SigningKey,
  issuer: string,
  target: Revocation["target"],
  chain: readonly Delegation[] = [],
  time = BigInt(Date.now()),
): Revocation {
  const authority = verifyChain(chain, key.did, undefined, time, () => false);
  requireValid(!authority.actsFor && authority.principal === issuer);
  return {
    issuer,
    target,
    key: key.publicKey,
    signature: key.signCose(revocationBytes({ issuer, target })),
  };
}

/** Writes the `COSE_Sign1` and then the revoker's key. */
export function encodeRevocation(statement: Revocation) {
  return coseRecord(
    revocationBytes(statement),
    statement.signature,
    statement.key,
  );
}

/** Reads one revocation without applying it. */
export function decodeRevocation(bytes: Bytes): Revocation {
  const { payload, signature, rest } = open(bytes);
  const r = reader(payload, revocationDomain);
  const record = {
    issuer: did(decoder.decode(r.bytes(57))),
    target: r.bool() ? did(decoder.decode(r.bytes(57))) : r.bytes(16),
    signature,
    key: endingKey(rest),
  };
  requireValid(r.rest().length === 0);
  return record;
}

/** Matches an already admitted home-space record against a link. */
export function revokes(record: Revocation, link: Delegation) {
  return record.issuer === link.issuer &&
    (typeof record.target === "string"
      ? record.target === link.delegate
      : record.target.toHex() === link.id.toHex());
}

/**
 * Returns the actor and source of access or throws on any invalid link.
 * RULING-PENDING(IDENT-4) RULING-PENDING(IDENT-7) RULING-PENDING(IDENT-20)
 */
export function verifyChain(
  links: readonly Delegation[],
  signer: string,
  stated: Scope | undefined,
  time: bigint,
  revoked: (link: Delegation) => boolean,
) {
  requireValid(links.length <= 4);
  // RULING-PENDING(IDENT-9) RULING-PENDING(IDENT-12)
  const issuer = links[0]?.issuer ?? did(signer);
  let principal = issuer;
  let expected = issuer;
  let actsFor = false;
  let scope = everythingScope;
  let expires: bigint | undefined;
  for (const [index, link] of links.entries()) {
    requireValid(
      link.kind !== "reads-for" && (index === 0 || !isControl(link)),
    );
    requireValid(
      link.issuer === expected && scope.further &&
        (expires === undefined ||
          (link.expires !== undefined && link.expires <= expires)) &&
        verifyDelegation(link, time) && scopeWithin(link.scope, scope) &&
        !revoked(link),
    );
    // RULING-PENDING(IDENT-13)
    if (link.kind === "acts-for") {
      principal = link.delegate;
      actsFor = true;
    }
    // RULING-PENDING(IDENT-14) A control statement conveys everything.
    scope = isControl(link) ? everythingScope : link.scope;
    expected = link.delegate;
    expires = link.expires;
  }
  requireValid(expected === signer);
  // RULING-PENDING(IDENT-17)
  if (stated !== undefined) {
    encodeScope(stated);
    requireValid(scopeWithin(stated, scope));
    scope = stated;
  }
  return {
    issuer,
    principal,
    actsFor,
    scope: decodeScope(encodeScope(scope)),
    expires,
  };
}

/** Additional access for reads only. Rows keep the person's label (IDENT-24). */
export interface ReadAuthority {
  /** Person whose own access the caller must check. */
  readsForPrincipal: string;

  /** Read limits shared by the session and the grant. */
  scope: Scope;

  /** Exclusive end of the shorter lifetime, in Unix milliseconds. */
  expires: bigint;
}

/** Intersects canonical DID lists into an independent, ordered copy. */
function intersect(a: Covered<string>, b: Covered<string>): Covered<string> {
  if (a === "all") return b === "all" ? "all" : b.slice();
  if (b === "all") return a.slice();
  const allowed = new Set(b);
  return a.filter((id) => allowed.has(id));
}

/**
 * Verifies the single grant presented beside a live `verifyChain()` result.
 * Throws if the grant is invalid or names another session principal.
 */
export function verifyReadsFor(
  session: ReturnType<typeof verifyChain>,
  grant: Delegation,
  time: bigint,
  revoked: (link: Delegation) => boolean,
): ReadAuthority {
  requireValid(
    grant.kind === "reads-for" && grant.delegate === session.principal &&
      grant.expires !== undefined &&
      (session.expires === undefined || time < session.expires) &&
      verifyDelegation(grant, time),
  );
  const reads = intersect(
    session.scope.reads ?? "all",
    grant.scope.reads ?? "all",
  );
  const authority: ReadAuthority = {
    readsForPrincipal: grant.issuer,
    scope: {
      spaces: intersect(session.scope.spaces, grant.scope.spaces),
      role: session.scope.role === "sender" ? "sender" : "reader",
      verbs: [],
      reads: reads === "all" ? undefined : reads,
      further: false,
    },
    expires: session.expires !== undefined && session.expires < grant.expires
      ? session.expires
      : grant.expires,
  };
  requireValid(!revoked(grant));
  return authority;
}

/** RULING-PENDING(IDENT-15) Checks the session and the signer's proof. */
export function verifyRevocation(
  record: Revocation,
  chain: readonly Delegation[],
  time: bigint,
  revoked: (link: Delegation) => boolean,
) {
  const signer = chain.at(-1)?.delegate ?? record.issuer;
  const authority = verifyChain(chain, signer, undefined, time, revoked);
  return !authority.actsFor && authority.principal === record.issuer &&
    verifyCose(record.key, revocationBytes(record), record.signature) ===
      signer;
}
