/** Bounded CRAB frames and the primitives shared by browser byte codecs. */

import {
  decodeText,
  encodeText,
  MAX_TEXT_UNITS,
} from "../../../core/abi/host-text.mjs";
import { limits } from "./limits.ts";

/** Maximum size of a CRAB frame. */
export const MAX_FRAME_BYTES = 16 * 1024 * 1024 + 64;

export { MAX_TEXT_UNITS };

const header = Uint8Array.of(0x43, 0x52, 0x41, 0x42, 1);
const maxCollection = 65_536;
const maxIdentifierBytes = 65_536;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** A complete frame or slice of an owned frame. */
export type Bytes = Uint8Array<ArrayBuffer>;

/** Orders byte strings of one length as their bytes compare. */
export function compareBytes(a: Bytes, b: Bytes) {
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

/** Connection-local address shared by a message and all its nested deltas. */
export interface Session {
  /** Assigned by the welcome. Absence denotes session zero. */
  readonly session?: number;
}

const sessionTag = 13;

/** Reads fixed-width little-endian values and bounded length-prefixed fields. */
export class FrameReader {
  readonly #bytes: Bytes;
  readonly #view: DataView;
  #offset = 0;

  /** Constructs an instance positioned at the start of the payload. */
  constructor(bytes: Bytes, format: "frame" | "payload" = "frame") {
    if (bytes.length > MAX_FRAME_BYTES) throw new RangeError("Oversized frame");
    this.#bytes = bytes;
    this.#view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (format === "frame" && header.some((byte) => this.u8() !== byte)) {
      throw new TypeError("Invalid CRAB header");
    }
  }

  /** Returns the next byte. */
  u8(): number {
    return this.#view.getUint8(this.#take(1));
  }

  /** Returns the next unsigned 32-bit integer. */
  u32(): number {
    return this.#view.getUint32(this.#take(4), true);
  }

  /** Returns the next unsigned 64-bit integer. */
  u64(): bigint {
    return this.#view.getBigUint64(this.#take(8), true);
  }

  /** Returns the next binary64 value. */
  f64(): number {
    return this.#view.getFloat64(this.#take(8), true);
  }

  /** Returns the boolean encoded in one byte. */
  bool(): boolean {
    const flag = this.u8();
    if (flag > 1) throw new TypeError("Invalid boolean");
    return flag === 1;
  }

  /** Returns a view of a bounded number of bytes. */
  bytes(length: number): Bytes {
    const start = this.#take(length);
    return this.#bytes.subarray(start, start + length);
  }

  /** Returns the next byte-length-prefixed field. */
  blob(): Bytes {
    return this.bytes(this.u32());
  }

  /** Returns an opaque raw identifier as a lowercase hex key. */
  identifier(allowRoot = false): string {
    const length = this.u32();
    if (allowRoot && length === 0) return "";
    if (length === 0 || length > maxIdentifierBytes) {
      throw new RangeError("Invalid identifier length");
    }
    return this.bytes(length).toHex();
  }

  /** Returns text preserving each UTF-16 code unit. */
  text(): string {
    const units = this.u32();
    if (units > MAX_TEXT_UNITS) throw new RangeError("Oversized text field");
    return decodeText(this.bytes(units * 2));
  }

  /** Returns a count-prefixed sequence of fields. */
  list<T>(read: () => T, limit = maxCollection): T[] {
    const count = this.u32();
    if (
      count > limit || count > maxCollection ||
      count > this.#bytes.length - this.#offset
    ) {
      throw new RangeError("Invalid collection length");
    }
    const values: T[] = [];
    for (let index = 0; index < count; index++) values.push(read());
    return values;
  }

  /** Consumes the bounded list of tagged fields at the end of a message. */
  endMessage(field?: (tag: number, bytes: Bytes) => void): Session {
    let session: number | undefined;
    const count = this.u32();
    if (count > maxCollection) throw new RangeError("Oversized field list");
    for (let i = 0; i < count; i++) {
      const tag = this.u8();
      if (tag === sessionTag) {
        if (session !== undefined || this.u32() !== 4) {
          throw new TypeError("Invalid session field");
        }
        session = this.u32();
        if (!session) throw new TypeError("Expected a nonzero session");
      } else if (field) field(tag, this.blob());
      else this.#take(this.u32());
    }
    this.end();
    return session === undefined ? {} : { session };
  }

  /** Whether the cursor is at the end of the frame. */
  get done(): boolean {
    return this.#offset === this.#bytes.length;
  }

  /** Returns the rest of the frame. */
  rest(): Bytes {
    return this.bytes(this.#bytes.length - this.#offset);
  }

  /** Requires that the frame end at the current cursor. */
  end(): void {
    if (!this.done) {
      throw new TypeError("Trailing frame bytes");
    }
  }

  #take(length: number): number {
    const start = this.#offset;
    if (
      !Number.isSafeInteger(length) || length < 0 ||
      length > this.#bytes.length - start
    ) {
      throw new RangeError("Truncated frame");
    }
    this.#offset += length;
    return start;
  }
}

/** Writes a single bounded CRAB frame. */
export class FrameWriter {
  #bytes: Bytes = new Uint8Array(128);
  #view = new DataView(this.#bytes.buffer);
  #offset = 0;

  /** Nested payloads share the enclosing frame header. */
  constructor(format: "frame" | "payload" = "frame") {
    if (format === "frame") this.bytes(header);
  }

  /** Writes a byte. */
  u8(value: number): void {
    checkUnsigned(value, 0xff);
    const offset = this.#reserve(1);
    this.#view.setUint8(offset, value);
  }

  /** Writes an unsigned 32-bit integer. */
  u32(value: number): void {
    checkUnsigned(value, 0xffff_ffff);
    const offset = this.#reserve(4);
    this.#view.setUint32(offset, value, true);
  }

  /** Writes an unsigned 64-bit integer. */
  u64(value: bigint): void {
    if (
      typeof value !== "bigint" || value < 0n ||
      value > 0xffff_ffff_ffff_ffffn
    ) {
      throw new RangeError("Invalid unsigned 64-bit integer");
    }
    const offset = this.#reserve(8);
    this.#view.setBigUint64(offset, value, true);
  }

  /** Writes a binary64 value. */
  f64(value: number): void {
    const offset = this.#reserve(8);
    this.#view.setFloat64(offset, value, true);
  }

  /** Writes a boolean in one byte. */
  bool(value: boolean): void {
    if (typeof value !== "boolean") throw new TypeError("Invalid boolean");
    this.u8(value ? 1 : 0);
  }

  /** Appends raw bytes. */
  bytes(value: Bytes): void {
    const offset = this.#reserve(value.length);
    this.#bytes.set(value, offset);
  }

  /** Writes a byte-length-prefixed field. */
  blob(value: Bytes): void {
    this.u32(value.length);
    this.bytes(value);
  }

  /** Writes the raw bytes of a lowercase hex identifier. */
  identifier(value: string): void {
    if (
      value.length === 0 || value.length > maxIdentifierBytes * 2 ||
      !/^(?:[0-9a-f]{2})+$/.test(value)
    ) {
      throw new TypeError("Invalid hex identifier");
    }
    this.blob(Uint8Array.fromHex(value));
  }

  /** Writes text unchanged, including unpaired surrogates. */
  text(value: string): void {
    if (value.length > MAX_TEXT_UNITS) throw new RangeError("Oversized text");
    const bytes = encodeText(value);
    this.u32(bytes.length / 2);
    this.bytes(bytes);
  }

  /** Writes a count-prefixed sequence of fields. */
  list<T>(values: readonly T[], write: (value: T) => void): void {
    if (values.length > maxCollection) {
      throw new RangeError("Oversized collection");
    }
    this.u32(values.length);
    for (const value of values) write(value);
  }

  /** Writes the message kind and reserves its body length. */
  messageKind(kind: number): void {
    this.u8(kind);
    this.u32(0);
  }

  /** Appends tagged fields and records the complete body length. */
  finishMessage(
    fields: readonly (readonly [number, Bytes])[] = [],
    session = 0,
  ): Bytes {
    if (session !== 0) {
      const number = new FrameWriter("payload");
      number.u32(session);
      fields = [...fields, [sessionTag, number.finish()]];
    }
    this.list(fields, ([tag, bytes]) => {
      this.u8(tag);
      this.blob(bytes);
    });
    const lengthOffset = header.length + 1;
    this.#view.setUint32(lengthOffset, this.#offset - lengthOffset - 4, true);
    return this.finish();
  }

  /** Returns an owned buffer with exactly the frame bytes. */
  finish(): Bytes {
    return this.#bytes.slice(0, this.#offset);
  }

  #reserve(length: number): number {
    const start = this.#offset;
    const end = start + length;
    if (end > MAX_FRAME_BYTES) throw new RangeError("Oversized frame");
    if (end > this.#bytes.length) {
      const next = new Uint8Array(
        Math.min(MAX_FRAME_BYTES, Math.max(end, this.#bytes.length * 2)),
      );
      next.set(this.#bytes);
      this.#bytes = next;
      this.#view = new DataView(next.buffer);
    }
    this.#offset = end;
    return start;
  }
}

function checkUnsigned(value: number, max: number): void {
  if (!Number.isInteger(value) || value < 0 || value > max) {
    throw new RangeError("Invalid unsigned integer");
  }
}

/** Returns a single session message with its body bounded by the frame. */
export function readEnvelope(bytes: Bytes) {
  const frame = new FrameReader(bytes);
  const kind = frame.u8();
  const body = frame.blob();
  frame.end();
  return { kind, body };
}

/**
 * Returns a copy of `frame` with other contents in one of its byte fields.
 *
 * @param field The field's contents, as the view of `frame` that a
 *   `FrameReader` returned.
 */
export function replaceField(frame: Bytes, field: Bytes, value: Bytes): Bytes {
  const start = field.byteOffset - frame.byteOffset;
  const writer = new FrameWriter("payload");
  writer.bytes(frame.subarray(0, start - 4));
  writer.blob(value);
  writer.bytes(frame.subarray(start + field.length));
  const bytes = writer.finish();
  const bodyStart = header.length + 5;
  new DataView(bytes.buffer).setUint32(
    header.length + 1,
    bytes.length - bodyStart,
    true,
  );
  return bytes;
}

/** Local delivery metadata. Only the transport can mark a received baseline. */
export const baselineMode = new WeakMap<Uint8Array, "live" | "discard">();

/** Copies a validated view message with the core's local mode and ordinal. */
export function deliveryFragment(
  bytes: Bytes,
  mode: number,
  ordinal: bigint,
  recovered?: readonly boolean[],
): Bytes {
  const { kind, body } = readEnvelope(bytes);
  if (kind < 4 || kind > 7 || body.length < 8) {
    throw new TypeError("Expected a view delivery");
  }
  if (recovered) {
    const writer = new FrameWriter();
    writer.u8(kind | mode);
    writer.u32(body.length + 4 + recovered.length);
    writer.u64(ordinal);
    writer.list(recovered, (answer) => writer.u8(Number(answer)));
    writer.bytes(body.subarray(8));
    return writer.finish();
  }
  const fragment = new Uint8Array(bytes);
  const discard = kind === 4 && baselineMode.get(bytes) === "discard";
  fragment[header.length] = discard ? 0x44 : kind | mode;
  new DataView(fragment.buffer).setBigUint64(
    body.byteOffset - bytes.byteOffset,
    ordinal,
    true,
  );
  return fragment;
}

/** Explains a limit of the browser core, given as its name and value. */
function pageLimit(detail: string): string | undefined {
  const [, name, value] = /^([a-z-]+) (\d{1,20})$/.exec(detail) ?? [];
  if (name === "plan-bytes") {
    return `The compiled patterns on this page exceed the limit of ${value} bytes.`;
  }
  if (name === "plans") {
    return `This page loaded more than ${value} compiled patterns, the most ` +
      "that one page can hold.";
  }
  return limits.some((limit) => limit === name)
    ? "The browser could not show this page, because it reached the limit " +
      `“${name}” (${value}).`
    : undefined;
}

/** Returns a CRAB success payload, or throws on an ABI error. */
export function readCoreReply(bytes: Bytes): Bytes {
  const reader = new FrameReader(bytes);
  switch (reader.u8()) {
    case 0:
      return reader.rest();
    case 1: {
      const code = utf8.decode(reader.blob());
      // Any other detail belongs to the core and may contain input data.
      const detail = utf8.decode(reader.blob());
      reader.end();
      const limit = code === "limit_exceeded" ? pageLimit(detail) : undefined;
      throw new Error(limit ?? "Core ABI call failed", {
        cause: /^[a-z0-9_-]{1,64}$/i.test(code) ? code : undefined,
      });
    }
    default:
      throw new TypeError("Invalid core reply status");
  }
}
