/** Tagged deployment control messages outside the row delivery sequence. */

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
  type Session,
} from "./binary.ts";
import {
  PUBLIC_KEY_LENGTH,
  readCoseSign1,
  SIGNATURE_LENGTH,
} from "@commonfabric/identity/cose";
import { checkPresenceLimits, type PresenceLimits } from "./presence.ts";

/** Formats and execution profiles accepted by an engine. */
export interface CoreSupport {
  formats: readonly number[];
  profiles: readonly string[];
}

/** The server's one-use challenge and clock in Unix milliseconds. */
export interface Challenge extends Session {
  kind: "challenge";
  nonce: Bytes;
  identity: string;
  time: bigint;
  offers: readonly string[];
  requires: readonly string[];
}

/** The connecting client's key, its signature and its capabilities. */
export type Open =
  & Session
  & {
    kind: "open";
    understands: readonly string[];
    requires: readonly string[];
    clientNonce: Bytes;
    /**
     * The signer's raw ML-DSA-65 public key, 1,952 bytes. Where the
     * connection has presented that key before, this is the key's 32-byte
     * thumbprint.
     */
    signingKey: Bytes;
    /**
     * A `COSE_Sign1` that `coseSign1()` wrote, whose signature that key made.
     */
    signature: Bytes;
    /** Delegations without their issuers' keys. */
    chain: readonly Bytes[];
    /**
     * The public keys of the issuers that `chain` and `readsFor` name and
     * that this connection has not presented before, in increasing byte
     * order.
     */
    keys?: readonly Bytes[];
    scope?: Bytes;
    readsFor?: Bytes;

    /** A signed personal-space creation request for this device's issuer. */
    home?: Bytes;

    client?: { name: string; build: string };
  }
  & ({ clientKind: "row"; firstView?: never; heldPlans?: never } | {
    clientKind: "engine";
    core: CoreSupport;
    /** Canonical UI address requested with an engine proof. */
    firstView?: string;

    /**
     * The hashes of plans that the browser kept, distinct and in increasing
     * order. The server leaves their bytes out of each `first`.
     */
    heldPlans?: readonly Bytes[];
  });

/** The authenticated session and its out-of-band request credential. */
export interface Welcome extends Session {
  kind: "welcome";
  /** Raw CONN-26 extension for transcript verification. */
  interaction?: Bytes;
  /** Features available when this session opened. */
  offers?: readonly string[];
  principal: string;
  expires: bigint;
  renewalNonce: Bytes;
  retryWindowMs: bigint;
  maxSessions?: number;
  limits: {
    message: number;
    window: number;
    eventsPerSecond: number;
    maxEventBytes?: number;
    /** Text counts UTF-16 code units before wire encoding. */
    maxValueBytes?: number;
    presence?: PresenceLimits;
  };
  token: Bytes;

  /**
   * The deployment's public key, 1,952 bytes. A connection's first `welcome`
   * carries it and a later one does not.
   */
  serverKey?: Bytes;

  /**
   * A `COSE_Sign1` that `coseSign1()` wrote, whose signature that key made.
   * Its payload is detached: it is the statement of the `welcome`.
   */
  serverSignature: Bytes;
}

const refusals = [
  "features",
  "update-required",
  "authentication",
  "unavailable",
] as const;
const endings = [
  "restart",
  "expired",
  "authority",
  "features",
  "protocol",
] as const;

/** The number that this client writes for a reason that it does not know. */
const unknownReason = 255;

function readEnd<R extends string>(reasons: readonly R[], number: number) {
  return reasons[number] ?? "unknown";
}

function writeEnd(reasons: readonly string[], reason: string) {
  return Uint8Array.of(
    reason === "unknown" ? unknownReason : reasons.indexOf(reason),
  );
}

/**
 * Terminal responses carry no space information. A reason that this client
 * does not know is `unknown`.
 */
export type EndSession =
  & Session
  & (
    | {
      kind: "refused";
      reason: typeof refusals[number] | "unknown";
      features: readonly string[];
      retryAfterMs?: number;
    }
    | {
      kind: "closing";
      reason: typeof endings[number] | "unknown";
      retryAfterMs?: number;
    }
  );

/**
 * Whether a session ended for a reason that this client does not know, and the
 * server states when to connect again (CONN-27).
 */
export function invitesBack(
  end: EndSession,
): end is EndSession & { retryAfterMs: number } {
  return end.reason === "unknown" && end.retryAfterMs !== undefined;
}

/** Complete set of handshake and session maintenance messages. */
export type Control =
  | Challenge
  | Open
  | Welcome
  | EndSession
  | { kind: "further"; session?: never }
  | Session
    & ({
      kind: "renew";
      signature: Bytes;
    } | { kind: "renewed"; expires: bigint; renewalNonce: Bytes });

const tags = {
  challenge: 13,
  open: 14,
  welcome: 15,
  refused: 16,
  renew: 17,
  renewed: 18,
  closing: 19,
  further: 30,
};
/** Size of a key's thumbprint (RFC 9679). */
const thumbprintBytes = 32;
/** One key for each link of a chain and one for a read grant. */
const maxOpenKeys = 5;
/** Size of a plan's hash. */
const planHashBytes = 32;
/** The plans that one session can name. */
const maxHeldPlans = 64;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** Orders byte strings of one length as their bytes compare. */
function compareBytes(a: Bytes, b: Bytes) {
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

/**
 * Returns the distinct keys among `keys` in the order the `keys` field of an
 * `open` requires.
 */
export function openKeys(keys: Iterable<Bytes>): Bytes[] {
  const sorted = [...keys].sort(compareBytes);
  return sorted.filter((key, i) =>
    i === 0 || compareBytes(sorted[i - 1], key) !== 0
  );
}

function payload(write: (w: FrameWriter) => void) {
  const w = new FrameWriter("payload");
  write(w);
  return w.finish();
}

function names(list: readonly string[]) {
  return payload((w) => w.list(list, (s) => w.text(s)));
}

/** Writes a canonical control envelope and checks the bounded fields. */
export function encodeControl(m: Control): Bytes {
  const w = new FrameWriter();
  w.messageKind(tags[m.kind]);
  const fields: [number, Bytes][] = [];
  const put = (tag: number, value: Bytes) => fields.push([tag, value]);
  const optionalU32 = (tag: number, value?: number) => {
    if (value !== undefined) put(tag, payload((w) => w.u32(value)));
  };
  switch (m.kind) {
    case "further":
      break;
    case "challenge":
      put(1, m.nonce);
      put(2, encoder.encode(m.identity));
      put(3, payload((w) => w.u64(m.time)));
      put(4, names(m.offers));
      put(5, names(m.requires));
      break;
    case "open":
      put(1, Uint8Array.of(m.clientKind === "engine" ? 1 : 0));
      put(2, names(m.understands));
      put(3, names(m.requires));
      put(4, m.clientNonce);
      put(5, m.signingKey);
      put(6, m.signature);
      put(7, payload((w) => w.list(m.chain, (b) => w.blob(b))));
      if (m.scope) put(8, m.scope);
      if (m.clientKind === "engine") {
        put(
          9,
          payload((w) => {
            w.list(m.core.formats, (n) => w.u32(n));
            w.list(m.core.profiles, (p) => {
              if (!/^[0-9a-f]{64}$/.test(p)) {
                throw new TypeError("Invalid execution profile");
              }
              w.bytes(Uint8Array.fromHex(p));
            });
          }),
        );
      }
      if (m.client) {
        const { name, build } = m.client;
        put(
          10,
          payload((w) => {
            w.text(name);
            w.text(build);
          }),
        );
      }
      if (m.keys?.length) {
        const keys = m.keys;
        // The field holds the keys end to end with no lengths, so two keys
        // of other sizes could add up to a length that a reader accepts.
        if (keys.some((key) => key.length !== PUBLIC_KEY_LENGTH)) {
          throw new TypeError("Invalid session keys");
        }
        put(16, payload((w) => keys.forEach((key) => w.bytes(key))));
      }
      if (m.readsFor) put(11, m.readsFor);
      if (m.home) put(12, m.home);
      if (m.firstView !== undefined) {
        const address = encoder.encode(m.firstView);
        if (
          m.clientKind !== "engine" || !address.length ||
          address.length > 2048 || !m.firstView.isWellFormed()
        ) {
          throw new TypeError("Invalid first view");
        }
        put(15, address);
      }
      if (m.heldPlans?.length) {
        const hashes = m.heldPlans;
        if (hashes.some((hash) => hash.length !== planHashBytes)) {
          throw new TypeError("Invalid held plans");
        }
        put(17, payload((w) => hashes.forEach((hash) => w.bytes(hash))));
      }
      break;
    case "welcome":
      put(1, encoder.encode(m.principal));
      put(2, payload((w) => w.u64(m.expires)));
      put(3, m.renewalNonce);
      put(4, payload((w) => w.u64(m.retryWindowMs)));
      put(
        5,
        payload((w) => {
          w.u32(m.limits.message);
          w.u32(m.limits.window);
          w.u32(m.limits.eventsPerSecond);
        }),
      );
      put(6, m.token);
      put(7, m.serverSignature);
      if (m.offers?.length) put(9, names(m.offers));
      optionalU32(10, m.limits.maxEventBytes);
      optionalU32(11, m.limits.maxValueBytes);
      if (m.limits.presence) {
        const p = checkPresenceLimits(m.limits.presence);
        put(
          12,
          payload((w) => {
            w.u32(p.maxPresenceBytes);
            w.u32(p.maxPresenceRatePerSec);
            w.u32(p.maxRoomEntries);
            w.u32(p.maxPrincipalRoomEntries);
            w.u32(p.presenceFlushIntervalMs);
          }),
        );
      }
      if (m.serverKey) put(15, m.serverKey);
      optionalU32(8, m.maxSessions);
      if (m.interaction) put(14, m.interaction);
      break;
    case "refused":
      put(1, writeEnd(refusals, m.reason));
      put(2, names(m.features));
      optionalU32(3, m.retryAfterMs);
      break;
    case "renew":
      put(1, m.signature);
      break;
    case "renewed":
      put(1, payload((w) => w.u64(m.expires)));
      put(2, m.renewalNonce);
      break;
    case "closing":
      put(1, writeEnd(endings, m.reason));
      optionalU32(2, m.retryAfterMs);
      break;
  }
  const bytes = w.finishMessage(fields, m.session);
  decodeControl(bytes);
  return bytes;
}

/** Requests release of one negotiated session in its mailbox order. */
export function encodeRelease(session: number): Bytes {
  const writer = new FrameWriter();
  writer.messageKind(44);
  return writer.finishMessage([], session);
}

/** Decodes exactly one control, skipping unknown extensions. */
export function decodeControl(bytes: Bytes): Control {
  const { kind, body } = readEnvelope(bytes);
  const lastTag = kind === tags.further
    ? 0
    : [5, 12, 15, 3, 1, 2, 2][kind - 13];
  if (lastTag === undefined) throw new TypeError("Unknown session control");
  const fields = new Map<number, Bytes>();
  const route = new FrameReader(body, "payload").endMessage((tag, b) => {
    // An `open` also holds its first view in tag 15, its issuers' keys in
    // tag 16 and its held plans in tag 17. Tags 13 and 14 belong to the route
    // and the interaction binding.
    if (
      tag < 1 || (kind === 15 && tag === 13) ||
      (tag > lastTag && !(kind === 14 && tag >= 15 && tag <= 17))
    ) return;
    if (fields.has(tag)) throw new TypeError("Duplicate session field");
    fields.set(tag, b);
  });
  const field = (tag: number, length?: number) => {
    const b = fields.get(tag);
    if (!b || length !== undefined && b.length !== length) {
      throw new TypeError("Invalid session field");
    }
    return b;
  };
  function read<T>(tag: number, run: (r: FrameReader) => T) {
    const r = new FrameReader(field(tag), "payload");
    const v = run(r);
    r.end();
    return v;
  }
  const text = (r: FrameReader) => {
    const s = r.text();
    if (!s.isWellFormed()) throw new TypeError("Invalid session text");
    return s;
  };
  const did = (tag: number) => {
    const d = decoder.decode(field(tag, 57));
    if (d.length !== 57) throw new TypeError("Invalid DID");
    return d;
  };
  const proof = (tag: number) => {
    readCoseSign1(field(tag));
    return field(tag);
  };
  const signingKey = (tag: number) => {
    const key = field(tag);
    if (key.length !== thumbprintBytes) field(tag, PUBLIC_KEY_LENGTH);
    return key;
  };
  /** Reads byte strings of one length that are distinct and in order. */
  const ordered = (tag: number, length: number, max: number, name: string) => {
    const all = field(tag);
    const count = all.length / length;
    if (!Number.isInteger(count) || count < 1 || count > max) {
      throw new TypeError("Invalid " + name);
    }
    const list = Array.from(
      { length: count },
      (_, i) => all.subarray(i * length, (i + 1) * length),
    );
    for (let i = 1; i < count; i++) {
      if (compareBytes(list[i - 1], list[i]) >= 0) {
        throw new TypeError("Invalid " + name);
      }
    }
    return list;
  };
  const list = (tag: number) => {
    const names = read(tag, (r) => r.list(() => text(r), 256));
    if (names.includes("") || new Set(names).size !== names.length) {
      throw new TypeError("Invalid features");
    }
    return names;
  };
  const time = (tag: number) => read(tag, (r) => r.u64());
  const wait = (tag: number) =>
    fields.has(tag) ? { retryAfterMs: read(tag, (r) => r.u32()) } : {};
  switch (kind) {
    case tags.further:
      if (route.session !== undefined) {
        throw new TypeError("Unexpected session");
      }
      return { kind: "further" };
    case 13:
      return {
        ...route,
        kind: "challenge",
        nonce: field(1, 16),
        identity: did(2),
        time: time(3),
        offers: list(4),
        requires: list(5),
      };
    case 14: {
      if (fields.get(11)?.length === 0) {
        throw new TypeError("Empty read delegation");
      }
      const type = field(1, 1)[0];
      const address = fields.get(15);
      if (address && (type !== 1 || !address.length || address.length > 2048)) {
        throw new TypeError("Invalid first view");
      }
      if (fields.has(17) && type !== 1) {
        throw new TypeError("Invalid held plans");
      }
      if (type > 1 || fields.has(9) !== (type === 1)) {
        throw new TypeError("Invalid client kind");
      }
      return {
        ...route,
        kind: "open",
        understands: list(2),
        requires: list(3),
        clientNonce: field(4, 16),
        signingKey: signingKey(5),
        signature: proof(6),
        ...(fields.has(16) &&
          {
            keys: ordered(16, PUBLIC_KEY_LENGTH, maxOpenKeys, "session keys"),
          }),
        chain: read(7, (r) => r.list(() => r.blob(), 4)),
        ...(fields.has(8) ? { scope: field(8) } : {}),
        ...(fields.has(11) && { readsFor: field(11) }),
        ...(fields.has(12) && { home: field(12) }),
        ...(type === 0 ? { clientKind: "row" as const } : {
          clientKind: "engine" as const,
          ...(address && { firstView: decoder.decode(address) }),
          ...(fields.has(17) && {
            heldPlans: ordered(17, planHashBytes, maxHeldPlans, "held plans"),
          }),
          core: read(
            9,
            (r) => ({
              formats: r.list(() => r.u32(), 256),
              profiles: r.list(() => r.bytes(32).toHex(), 256),
            }),
          ),
        }),
        ...(fields.has(10)
          ? { client: read(10, (r) => ({ name: text(r), build: text(r) })) }
          : {}),
      };
    }
    case 15: {
      const maxSessions = fields.has(8) ? read(8, (r) => r.u32()) : undefined;
      if (maxSessions === 0) throw new TypeError("Invalid session limit");
      return {
        ...route,
        kind: "welcome",
        ...(fields.has(14) && { interaction: field(14) }),
        ...(fields.has(9) && { offers: list(9) }),
        ...(maxSessions && { maxSessions }),
        principal: did(1),
        expires: time(2),
        renewalNonce: field(3, 16),
        retryWindowMs: time(4),
        limits: read(
          5,
          (r) => ({
            message: r.u32(),
            window: r.u32(),
            eventsPerSecond: r.u32(),
            ...(fields.has(10) && { maxEventBytes: read(10, (b) => b.u32()) }),
            ...(fields.has(11) && { maxValueBytes: read(11, (b) => b.u32()) }),
            ...(fields.has(12) &&
              {
                presence: read(12, (b) =>
                  checkPresenceLimits({
                    maxPresenceBytes: b.u32(),
                    maxPresenceRatePerSec: b.u32(),
                    maxRoomEntries: b.u32(),
                    maxPrincipalRoomEntries: b.u32(),
                    presenceFlushIntervalMs: b.u32(),
                  })),
              }),
          }),
        ),
        token: field(6, 32),
        ...(fields.has(15) && { serverKey: field(15, PUBLIC_KEY_LENGTH) }),
        serverSignature: proof(7),
      };
    }
    case 16: {
      return {
        ...route,
        kind: "refused",
        reason: readEnd(refusals, field(1, 1)[0]),
        features: list(2),
        ...wait(3),
      };
    }
    case 17:
      return { ...route, kind: "renew", signature: field(1, SIGNATURE_LENGTH) };
    case 18:
      return {
        ...route,
        kind: "renewed",
        expires: time(1),
        renewalNonce: field(2, 16),
      };
    case 19: {
      const reason = readEnd(endings, field(1, 1)[0]);
      return { ...route, kind: "closing", reason, ...wait(2) };
    }
    default:
      throw new TypeError("Expected session control");
  }
}
