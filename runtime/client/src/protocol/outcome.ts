/** Encodes CALL-11 through CALL-17 using the ABI's stored value tags. */

import { type Bytes, FrameReader, FrameWriter } from "./binary.ts";
import { type BlobRef, readBlobRef, writeBlobRef } from "./blob.ts";
import { limits } from "./limits.ts";
import type { Positions } from "./messages.ts";

/** Typed return values. Numeric field IDs retain the plan's record layout. */
export type ResultValue =
  | BlobRef
  | { readonly kind: "unit" }
  | { readonly kind: "bool"; readonly value: boolean }
  | { readonly kind: "int"; readonly value: bigint }
  | { readonly kind: "number"; readonly value: number }
  | { readonly kind: "text" | "ref"; readonly value: string }
  | { readonly kind: "bytes" | "opaque"; readonly value: Bytes }
  | { readonly kind: "enum"; readonly value: number }
  | {
    readonly kind: "decimal";
    readonly coefficient: bigint;
    readonly scale: number;
  }
  | {
    readonly kind: "record";
    readonly fields: ReadonlyMap<number, ResultValue>;
  }
  | {
    readonly kind: "array";
    readonly items: readonly (ResultValue | undefined)[];
  }
  | {
    readonly kind: "union";
    readonly tag: number;
    readonly value?: ResultValue;
  }
  | { readonly kind: "vector"; readonly bits: readonly number[] };

/** Result visibility is independent of a successful commit. */
export type Shown<T> = { readonly kind: "value"; readonly value: T } | {
  readonly kind: "withheld";
};

/** Allocation site and server identity in lowercase hex. */
export interface Minted {
  /** Permanent site ID. */
  readonly site: string;

  /** Allocation index at this site. */
  readonly ordinal: bigint;

  /** Confirmed row ID. */
  readonly id: string;
}

/** Closed reason classes in wire order. */
const classes = [
  "invalid",
  "not-found",
  "expired",
  "dependency",
  "handler",
  "policy",
  "guard",
  "evidence",
  "budget",
  "unavailable",
  "stale-render",
  "role",
  "session",
  "unsupported",
] as const;

/**
 * What the last three classes state beside their name, in wire order. It
 * follows from the plan, the session or the server's build, and says nothing
 * about data.
 */
const cases = {
  role: ["sender", "reader", "writer", "owner"],
  session: ["ended", "scope"],
  unsupported: [
    "branch",
    "call",
    "argument",
    "tab-value",
    "file",
    "linked",
    "instance",
    "tables",
    "service",
    "agent-queue",
    "proposal",
  ],
} as const;

/** A class of refusal that states a case without a label. */
type Stated = {
  readonly [C in keyof typeof cases]: {
    readonly class: C;
    /** Missing if this client does not know the case. */
    readonly case?: typeof cases[C][number];
    readonly detail?: never;
  };
}[keyof typeof cases];

/** What this client writes in place of a tag that it could not read. */
const unknownTag = 255;

/** Static identifier for a rejection or refusal. */
export type ReasonClass = typeof classes[number] | "unknown";

/** Reads a reason from a merge verdict, which carries only its class. */
export function mergeReason(code: number): Reason {
  return { class: classes[code] ?? "unavailable" };
}

/** A bound that was reached and its value. */
export interface Bound {
  readonly limit: typeof limits[number];
  readonly value: bigint;
}

/** Only the handler's own throw can carry text. */
export type Reason =
  | { readonly class: "invalid" | "evidence"; readonly detail?: number }
  | { readonly class: "expired"; readonly detail?: bigint }
  | {
    readonly class: "dependency" | "guard" | "handler";
    readonly detail?: string;
  }
  | {
    readonly class: "policy";
    readonly detail?: {
      readonly function: number;
      readonly instruction: number;
      readonly source: number;
      readonly destination: number;
    };
  }
  | { readonly class: "budget"; readonly detail?: Bound }
  | Stated
  | {
    readonly class: "not-found" | "unavailable" | "stale-render" | "unknown";
    readonly detail?: never;
  };

/** A session dictionary entry with the kernel label encoded as hex. */
export interface ObservationLabel {
  readonly id: number;
  readonly label: string;
}

// Check the kernel evidence layout before retaining an opaque dictionary
// entry. A malformed atom must fail the whole message on both clients.
function checkLabel(bytes: Bytes) {
  const r = new FrameReader(bytes, "payload");
  const invalid = (): never => {
    throw new TypeError("Invalid kernel label");
  };
  const text = () => {
    if (!r.text().isWellFormed()) invalid();
  };
  const optional = () => {
    if (r.bool()) text();
  };
  const atom = () => {
    switch (r.u8()) {
      case 0:
      case 1:
      case 2:
        return text();
      case 3:
      case 4:
        r.u64();
        return;
      case 5:
        switch (r.u8()) {
          case 0:
            text();
            optional();
            optional();
            return optional();
          case 1:
            text();
            text();
            text();
            return text();
          case 2:
            text();
            optional();
            return optional();
          default:
            return invalid();
        }
      case 6:
        r.bytes(32);
        return;
      default:
        return invalid();
    }
  };
  r.list(() => r.list(atom));
  r.list(() => {
    switch (r.u8()) {
      case 0:
        text();
        if (r.bool()) atom();
        return;
      case 1:
        text();
        return optional();
      case 2: {
        const source = r.u8();
        if (source > 3 || (source === 1 && r.u8() !== 0)) invalid();
        text();
        text();
        text();
        text();
        if (source === 3) text();
        return;
      }
      case 3:
      case 4:
        return text();
      case 5:
        text();
        return text();
      case 6:
        text();
        text();
        text();
        text();
        r.bytes(32);
        return;
      default:
        return invalid();
    }
  });
  r.end();
}

export function readObservation(bytes: Bytes): ObservationLabel {
  const r = new FrameReader(bytes, "payload");
  const id = r.u32();
  const label = r.blob();
  r.end();
  if (!id || label.length < 8 || label.length > 65536) {
    throw new RangeError("Invalid observation label");
  }
  checkLabel(label);
  return { id, label: label.toHex() };
}

export function writeObservation(entry: ObservationLabel): Bytes {
  const w = new FrameWriter("payload");
  const label = Uint8Array.fromHex(entry.label);
  if (!entry.id || label.length < 8 || label.length > 65536) {
    throw new RangeError("Invalid observation label");
  }
  checkLabel(label);
  w.u32(entry.id);
  w.blob(label);
  return w.finish();
}

/** The most names in one notice, and the most UTF-8 bytes in one of them. */
const maxLostNames = 8;
const maxLostNameBytes = 128;

/** What an event wrote and its commit did not keep. */
export interface NotKept {
  /** The names of the fields, as far as this session may have them. */
  readonly fields: readonly string[];

  /** Whether the event lost a value of a field that has no name here. */
  readonly others: boolean;
}

function readNotKept(bytes: Bytes): NotKept {
  if (!bytes.length) return { fields: [], others: true };
  const r = new FrameReader(bytes, "payload");
  const others = r.bool();
  const fields = r.list(() => {
    const name = r.blob();
    if (!name.length || name.length > maxLostNameBytes) {
      throw new RangeError("Invalid name of a dropped value");
    }
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true })
      .decode(name);
  }, maxLostNames);
  r.end();
  if (!fields.length) throw new TypeError("Missing name of a dropped value");
  return { fields, others };
}

function writeNotKept({ fields, others }: NotKept): Bytes {
  if (!fields.length) {
    if (!others) throw new TypeError("Missing name of a dropped value");
    return new Uint8Array();
  }
  if (fields.length > maxLostNames) {
    throw new RangeError("Too many names of dropped values");
  }
  const w = new FrameWriter("payload");
  w.bool(others);
  w.list(fields, (field) => {
    const name = new TextEncoder().encode(field);
    if (!name.length || name.length > maxLostNameBytes) {
      throw new RangeError("Invalid name of a dropped value");
    }
    w.blob(name);
  });
  return w.finish();
}

/** Caller-visible part of a settled receipt. */
export type Disposition =
  | {
    readonly kind: "committed";
    readonly positions: Positions;
    readonly result: Shown<ResultValue>;
    /** Canonical destination supplied for a visible Opened result. */
    readonly opened?: string;
    readonly resultLabel?: ObservationLabel;
    readonly minted: readonly Minted[];
    /**
     * The commit dropped a value that the event wrote, because the instance
     * runs an earlier version and the installed one has no such field.
     */
    readonly notKept?: NotKept;
  }
  | {
    readonly kind: "refused";
    readonly detailLabel?: ObservationLabel;
    readonly reason: Reason;
  }
  | { readonly kind: "fault" | "plan-changed" | "undisclosed" };

/** A receipt released in a frame or a successful installation response. */
export type Outcome = Disposition & {
  /** The observation when the reply has no visible result or detail. */
  readonly dispositionLabel?: ObservationLabel;
  readonly generation: bigint;
  readonly requestId?: number;
};

/**
 * Admission responses can be retried without consuming the event ID. An
 * `unknown` response has a kind that this client does not know, so the event
 * may have taken effect (CONN-28).
 */
export type Response =
  | Outcome
  | {
    readonly kind: "busy";
    readonly retryAfterMs: number;
  }
  | { readonly kind: "rejected"; readonly reason: Reason }
  | {
    readonly kind: "unknown";
  };

/** Requires a canonical 32-byte identifier. */
function fixed(w: FrameWriter, id: string): void {
  if (!/^[a-f0-9]{64}$/.test(id)) throw new TypeError("Invalid row or site ID");
  w.bytes(Uint8Array.fromHex(id));
}

/** Decodes the same depth-bounded stored value as the Rust ABI. */
export function readValue(r: FrameReader, depth = 0): ResultValue {
  if (depth >= 32) throw new RangeError("Nested result exceeds depth limit");
  const child = () => readValue(r, depth + 1);
  switch (r.u8()) {
    case 0:
      return { kind: "unit" };
    case 1:
      return { kind: "bool", value: r.bool() };
    case 2:
      return { kind: "int", value: BigInt.asIntN(64, r.u64()) };
    case 3:
      return { kind: "number", value: r.f64() };
    case 4:
      return { kind: "text", value: r.text() };
    case 5:
      return { kind: "bytes", value: r.blob() };
    case 6:
      return { kind: "ref", value: r.bytes(32).toHex() };
    case 7:
      return { kind: "enum", value: r.u32() };
    case 8:
      return {
        kind: "decimal",
        coefficient: BigInt.asIntN(64, r.u64()),
        scale: r.u32(),
      };
    case 9: {
      const entries = r.list(() => [r.u32(), child()] as const);
      const fields = new Map(entries);
      if (fields.size !== entries.length) {
        throw new TypeError("Duplicate result field");
      }
      return { kind: "record", fields };
    }
    case 10:
      return {
        kind: "array",
        items: r.list(() => r.bool() ? child() : undefined),
      };
    case 11: {
      const tag = r.u32();
      return r.bool()
        ? { kind: "union", tag, value: child() }
        : { kind: "union", tag };
    }
    case 12:
      return { kind: "vector", bits: r.list(() => r.u32()) };
    case 13:
      return { kind: "opaque", value: r.blob() };
    case 14:
      return readBlobRef(r);
    default:
      throw new TypeError("Invalid result value");
  }
}

/** Writes a signed ABI integer without wrapping oversized inputs. */
function signed(w: FrameWriter, n: bigint): void {
  if (BigInt.asIntN(64, n) !== n) {
    throw new RangeError("Invalid signed integer");
  }
  w.u64(BigInt.asUintN(64, n));
}

/** Encodes the result when a host splits a frame by space. */
export function writeValue(w: FrameWriter, v: ResultValue, depth = 0): void {
  if (depth >= 32) throw new RangeError("Nested result exceeds depth limit");
  const optional = (value?: ResultValue) => {
    w.bool(value !== undefined);
    if (value !== undefined) writeValue(w, value, depth + 1);
  };
  switch (v.kind) {
    case "unit":
      return w.u8(0);
    case "bool":
      w.u8(1);
      return w.bool(v.value);
    case "int":
      w.u8(2);
      return signed(w, v.value);
    case "number":
      w.u8(3);
      return w.f64(v.value);
    case "text":
      w.u8(4);
      return w.text(v.value);
    case "bytes":
      w.u8(5);
      return w.blob(v.value);
    case "ref":
      w.u8(6);
      return fixed(w, v.value);
    case "enum":
      w.u8(7);
      return w.u32(v.value);
    case "decimal":
      w.u8(8);
      signed(w, v.coefficient);
      return w.u32(v.scale);
    case "record":
      w.u8(9);
      return w.list([...v.fields].sort(([a], [b]) => a - b), ([key, item]) => {
        w.u32(key);
        writeValue(w, item, depth + 1);
      });
    case "array":
      w.u8(10);
      return w.list(v.items, optional);
    case "union":
      w.u8(11);
      w.u32(v.tag);
      return optional(v.value);
    case "vector":
      w.u8(12);
      return w.list(v.bits, (n) => w.u32(n));
    case "opaque":
      w.u8(13);
      return w.blob(v.value);
    case "blob":
      w.u8(14);
      return writeBlobRef(w, v);
    default:
      throw new TypeError("Invalid result value");
  }
}

/** Skips the entire detail of a class that this client does not know. */
export function readReason(
  r: FrameReader,
): { reason: Reason; present: boolean } {
  const tag = r.u8();
  const code = classes[tag];
  const bytes = r.blob();
  if (code === undefined) {
    return { reason: { class: "unknown" }, present: !!bytes.length };
  }
  if (!bytes.length) return { reason: { class: code }, present: false };
  const d = new FrameReader(bytes, "payload");
  if (code === "role" || code === "session" || code === "unsupported") {
    const stated = { class: code, case: cases[code][d.u8()] } as Stated;
    d.end();
    if (code === "role" && stated.case === undefined) {
      return { reason: { class: "unavailable" }, present: false };
    }
    return { reason: stated, present: false };
  }
  let reason: Reason;
  switch (code) {
    case "handler":
      reason = { class: code, detail: d.text() };
      break;
    case "invalid":
    case "evidence":
      reason = { class: code, detail: d.u32() };
      break;
    case "expired":
      reason = { class: code, detail: d.u64() };
      break;
    case "dependency":
      reason = { class: code, detail: d.identifier() };
      break;
    case "guard":
      reason = { class: code, detail: d.bytes(32).toHex() };
      break;
    case "policy":
      reason = {
        class: code,
        detail: {
          function: d.u32(),
          instruction: d.u32(),
          source: d.u32(),
          destination: d.u32(),
        },
      };
      break;
    case "budget": {
      // A later bound has no name in this client.
      const limit = limits[d.u8()];
      const value = d.u64();
      reason = limit === undefined
        ? { class: code }
        : { class: code, detail: { limit, value } };
      break;
    }
    default:
      throw new TypeError("Unexpected refusal detail");
  }
  d.end();
  return { reason, present: true };
}

/** Bounds every detail separately so readers can skip unknown classes. */
function writeReason(
  w: FrameWriter,
  reason: Reason,
): void {
  w.u8(
    reason.class === "unknown" ? unknownTag : classes.indexOf(reason.class),
  );
  const d = new FrameWriter("payload");
  if (
    reason.class === "role" || reason.class === "session" ||
    reason.class === "unsupported"
  ) {
    const known: readonly string[] = cases[reason.class];
    // A case that this client does not know stays unknown to the next reader.
    d.u8(reason.case === undefined ? 255 : known.indexOf(reason.case));
  } else if (reason.detail !== undefined) {
    switch (reason.class) {
      case "handler":
        d.text(reason.detail);
        break;
      case "invalid":
      case "evidence":
        d.u32(reason.detail);
        break;
      case "expired":
        d.u64(reason.detail);
        break;
      case "dependency":
        d.identifier(reason.detail);
        break;
      case "guard":
        fixed(d, reason.detail);
        break;
      case "policy":
        d.u32(reason.detail.function);
        d.u32(reason.detail.instruction);
        d.u32(reason.detail.source);
        d.u32(reason.detail.destination);
        break;
      case "budget":
        d.u8(limits.indexOf(reason.detail.limit));
        d.u64(reason.detail.value);
        break;
      default:
        throw new TypeError("Unexpected refusal detail");
    }
  }
  w.blob(d.finish());
}

/** Reads one complete reply including any tagged extensions. */
export function readResponse(frame: FrameReader): Response {
  const r = new FrameReader(frame.blob(), "payload");
  const tag = r.u8();
  if (tag > 6) return { kind: "unknown" };
  let reply: Exclude<Response, { kind: "unknown" }>;
  let pendingDetail = false;
  if (tag === 3) reply = { kind: "busy", retryAfterMs: r.u32() };
  else if (tag === 6) {
    reply = { kind: "rejected", reason: readReason(r).reason };
  } else {
    const generation = r.u64();
    const meta = r.bool() ? { generation, requestId: r.u32() } : { generation };
    switch (tag) {
      case 0: {
        const space = r.u64();
        const positions = r.bool() ? { space, user: r.u64() } : { space };
        const result: Shown<ResultValue> = r.bool()
          ? { kind: "value", value: readValue(r) }
          : { kind: "withheld" };
        const minted = r.list(() => ({
          site: r.bytes(32).toHex(),
          ordinal: r.u64(),
          id: r.bytes(32).toHex(),
        }));
        reply = { ...meta, kind: "committed", positions, result, minted };
        break;
      }
      case 1: {
        const { reason, present } = readReason(r);
        pendingDetail = present;
        reply = { ...meta, kind: "refused", reason };
        break;
      }
      case 2:
        reply = { ...meta, kind: "fault" };
        break;
      case 4:
        reply = { ...meta, kind: "plan-changed" };
        break;
      case 5:
        reply = { ...meta, kind: "undisclosed" };
        break;
      default:
        throw new TypeError("Invalid event outcome tag");
    }
  }
  const hadDetail = pendingDetail;
  r.endMessage((tag, bytes) => {
    if (
      tag === 1 && reply.kind === "committed" &&
      reply.result.kind === "value" && !reply.resultLabel
    ) {
      reply = { ...reply, resultLabel: readObservation(bytes) };
    } else if (
      tag === 2 && reply.kind === "refused" &&
      pendingDetail
    ) {
      pendingDetail = false;
      const detailLabel = readObservation(bytes);
      if (reply.reason.detail !== undefined) {
        reply = {
          ...reply,
          kind: "refused",
          reason: reply.reason,
          detailLabel,
        };
      }
    } else if (tag === 3) {
      if (
        reply.kind !== "committed" || reply.result.kind !== "value" ||
        reply.result.value.kind !== "ref" || reply.opened !== undefined
      ) throw new TypeError("Invalid opened result");
      reply = {
        ...reply,
        opened: new TextDecoder("utf-8", { fatal: true }).decode(bytes),
      };
    } else if (tag === 4) {
      if (reply.kind !== "committed" || reply.notKept) {
        throw new TypeError("Unexpected notice of a dropped value");
      }
      reply = { ...reply, notKept: readNotKept(bytes) };
    } else if (tag === 5) {
      // The data of an unknown class can be a detail or a case, so its one
      // label can have either tag.
      const eitherTag = pendingDetail && reply.kind === "refused" &&
        reply.reason.class === "unknown";
      if (
        !hasDispositionOnly(reply) || reply.dispositionLabel ||
        hadDetail && !eitherTag
      ) {
        throw new TypeError("Unexpected disposition label");
      }
      pendingDetail = false;
      reply = { ...reply, dispositionLabel: readObservation(bytes) };
    } else if (tag === 1 || tag === 2) {
      throw new TypeError("Unexpected observation label");
    }
  });
  return reply;
}

function hasDispositionOnly(reply: Response): reply is Outcome {
  return reply.kind === "fault" || reply.kind === "plan-changed" ||
    (reply.kind === "refused" && reply.reason.detail === undefined) ||
    (reply.kind === "committed" && reply.result.kind === "withheld");
}

/** Writes a length-delimited reply with room for tagged extensions. */
export function writeResponse(
  frame: FrameWriter,
  reply: Response,
): void {
  const w = new FrameWriter("payload");
  if (reply.kind === "unknown") {
    w.u8(unknownTag);
    return frame.blob(w.finish());
  }
  w.u8(
    [
      "committed",
      "refused",
      "fault",
      "busy",
      "plan-changed",
      "undisclosed",
      "rejected",
    ].indexOf(reply.kind),
  );
  if (reply.kind === "busy") w.u32(reply.retryAfterMs);
  else if (reply.kind === "rejected") writeReason(w, reply.reason);
  else {
    w.u64(reply.generation);
    w.bool(reply.requestId !== undefined);
    if (reply.requestId !== undefined) w.u32(reply.requestId);
    if (reply.kind === "refused") writeReason(w, reply.reason);
    if (reply.kind === "committed") {
      w.u64(reply.positions.space);
      w.bool(reply.positions.user !== undefined);
      if (reply.positions.user !== undefined) w.u64(reply.positions.user);
      w.bool(reply.result.kind === "value");
      if (reply.result.kind === "value") writeValue(w, reply.result.value);
      w.list(reply.minted, ({ site, ordinal, id }) => {
        fixed(w, site);
        w.u64(ordinal);
        fixed(w, id);
      });
    }
  }
  const entry = reply.kind === "committed"
    ? reply.resultLabel
    : reply.kind === "refused"
    ? reply.detailLabel
    : undefined;
  const disposition = "generation" in reply
    ? reply.dispositionLabel
    : undefined;
  if (disposition && (entry || !hasDispositionOnly(reply))) {
    throw new TypeError("Unexpected disposition label");
  }
  const opened = reply.kind === "committed" ? reply.opened : undefined;
  const notKept = reply.kind === "committed" ? reply.notKept : undefined;
  w.u32(
    Number(!!entry || !!disposition) + Number(opened !== undefined) +
      Number(!!notKept),
  );
  if (disposition) {
    w.u8(5);
    w.blob(writeObservation(disposition));
  }
  if (notKept) {
    w.u8(4);
    w.blob(writeNotKept(notKept));
  }
  if (opened !== undefined) {
    w.u8(3);
    w.blob(new TextEncoder().encode(opened));
  }
  if (entry) {
    if (
      (reply.kind === "committed" && reply.result.kind !== "value") ||
      (reply.kind === "refused" && reply.reason.detail === undefined)
    ) throw new TypeError("Unexpected observation label");
    w.u8(reply.kind === "committed" ? 1 : 2);
    w.blob(writeObservation(entry));
  }
  frame.blob(w.finish());
}
