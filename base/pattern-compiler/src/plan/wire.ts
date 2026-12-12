/** Binary primitives and composition rules for the version 1 plan wire schema. */

import { decodeULEB128, encodeULEB128 } from "@commonfabric/bytes/leb128";
import { utf8ByteLength } from "@commonfabric/text/utf8";
import { encodeWtf8 } from "@commonfabric/text/wtf8";

const MAX_BYTES = 16 * 1024 * 1024;
const MAX_COUNT = 65_536;
const MAX_ENTRIES = 262_144;
const MAX_DEPTH = 64;
const MAX_U32 = 0xffff_ffff;
const MAX_U64 = (1n << 64n) - 1n;
const CANONICAL_NAN = 0x7ff8_0000_0000_0000n;

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** The canonical wire rule violated at a byte offset. */
export class PlanCodecError extends Error {
  #rule: string;
  #offset: number;

  constructor(rule: string, offset: number, detail?: string) {
    super(
      `${rule} at byte ${offset}${detail === undefined ? "" : ` (${detail})`}`,
    );
    this.name = "PlanCodecError";
    this.#rule = rule;
    this.#offset = offset;
  }

  /** Name of the violated wire rule. */
  get rule(): string {
    return this.#rule;
  }

  /** Byte cursor in the frame being processed. */
  get offset(): number {
    return this.#offset;
  }
}

/** Lexicographic comparison of complete encoded byte sequences. */
export function compareBytes(left: Uint8Array, right: Uint8Array): number {
  const length = Math.min(left.length, right.length);
  for (let i = 0; i < length; i++) {
    const order = left[i] - right[i];
    if (order !== 0) return order;
  }
  return left.length - right.length;
}

/** Shared limits on active records and the sum of container sizes. */
abstract class Frame {
  #depth = 0;
  #entries = 0;

  abstract get position(): number;

  fail(rule: string, detail?: string): never {
    throw new PlanCodecError(rule, this.position, detail);
  }

  nested<T>(visit: () => T): T {
    if (this.#depth === MAX_DEPTH) this.fail("LimitExceeded", "nesting depth");
    this.#depth++;
    try {
      return visit();
    } finally {
      this.#depth--;
    }
  }

  countEntries(count: number): void {
    if (count > MAX_COUNT || count > MAX_ENTRIES - this.#entries) {
      this.fail("LimitExceeded", "container entries");
    }
    this.#entries += count;
  }
}

/** A bounded frame writer. */
export class Writer extends Frame {
  #buffer = new Uint8Array(256);
  #position = 0;

  get position(): number {
    return this.#position;
  }

  /** Bytes available for the rest of this frame. */
  get remaining(): number {
    return MAX_BYTES - this.#position;
  }

  /** A view valid until the next write. */
  view(start = 0): Uint8Array {
    return this.#buffer.subarray(start, this.#position);
  }

  finish(): Uint8Array<ArrayBuffer> {
    return this.#buffer.slice(0, this.#position);
  }

  bytes(bytes: Uint8Array): void {
    this.#reserve(bytes.length);
    this.#buffer.set(bytes, this.#position);
    this.#position += bytes.length;
  }

  tag(tag: number): void {
    this.#reserve(1);
    this.#buffer[this.#position++] = tag;
  }

  blob(bytes: Uint8Array): void {
    u32.write(this, bytes.length);
    this.bytes(bytes);
  }

  count(count: number): void {
    this.countEntries(count);
    u32.write(this, count);
  }

  orderKeys<K, V>(
    entries: Iterable<readonly [K, V]>,
    key: Codec<K>,
  ): [Uint8Array, V][] {
    const start = this.#position;
    const ranges: { offset: number; value: V }[] = [];
    for (const [entryKey, value] of entries) {
      ranges.push({ offset: this.#position - start, value });
      key.write(this, entryKey);
    }

    // Capture all keys under the frame's remaining byte and entry budgets.
    const keys = this.view(start).slice();
    this.#position = start;
    return ranges.map(({ offset, value }, index): [Uint8Array, V] => [
      keys.subarray(offset, ranges[index + 1]?.offset ?? keys.length),
      value,
    ]).sort(([left], [right]) => compareBytes(left, right));
  }

  #reserve(count: number): void {
    const end = this.#position + count;
    if (end > MAX_BYTES) this.fail("LimitExceeded", "frame bytes");
    if (end > this.#buffer.length) {
      const capacity = Math.min(
        MAX_BYTES,
        Math.max(end, this.#buffer.length * 2),
      );
      const buffer = new Uint8Array(capacity);
      buffer.set(this.view());
      this.#buffer = buffer;
    }
  }
}

/** A bounded frame reader. */
export class Reader extends Frame {
  /** Inspects the next tag without consuming it. */
  peekTag(): number | undefined {
    return this.#buffer[this.#position];
  }
  #buffer: Uint8Array<ArrayBuffer>;
  #position = 0;

  /** Constructs an instance over one bounded snapshot of the supplied slice. */
  constructor(bytes: Uint8Array) {
    super();
    const length = bytes.length;
    if (length > MAX_BYTES) {
      throw new PlanCodecError("LimitExceeded", MAX_BYTES, "frame bytes");
    }
    // An explicit view length also bounds the copy of a growable shared buffer.
    this.#buffer = new Uint8Array(
      new Uint8Array(bytes.buffer, bytes.byteOffset, length),
    );
  }

  get position(): number {
    return this.#position;
  }

  /** Consumes the frame marker, reporting the first missing or differing byte. */
  expectMagic(magic: Uint8Array): void {
    for (const expected of magic) {
      if (this.#buffer[this.#position] !== expected) this.fail("InvalidMagic");
      this.#position++;
    }
  }

  bytes(count: number): Uint8Array {
    const end = this.#position + count;
    if (end > this.#buffer.length) this.fail("UnexpectedEnd");
    const result = this.#buffer.subarray(this.#position, end);
    this.#position = end;
    return result;
  }

  view(start: number): Uint8Array {
    return this.#buffer.subarray(start, this.#position);
  }

  tag(): number {
    if (this.#position === this.#buffer.length) this.fail("UnexpectedEnd");
    return this.#buffer[this.#position++];
  }

  unsigned32(): number {
    const start = this.#position;
    let decoded;
    try {
      decoded = decodeULEB128(this.#buffer, start);
    } catch {
      const fifthByte = this.#buffer[start + 4] ?? 0;
      if ((fifthByte & 0x7f) > 0x0f) {
        this.#position = start + 5;
        this.fail("InvalidInteger", "u32");
      }
      // Use `u64` to locate the first missing byte of a truncated prefix.
      u64.read(this);
      this.fail("InvalidInteger", "u32");
    }
    this.#position = decoded.nextIndex;
    if (this.#position - start > 1 && this.#buffer[this.#position - 1] === 0) {
      this.fail("InvalidInteger", "non-minimal LEB128");
    }
    return decoded.value;
  }

  blob(): Uint8Array {
    const length = u64.read(this);
    if (length > MAX_BYTES) this.fail("LimitExceeded", "blob bytes");
    return this.bytes(Number(length));
  }

  count(): number {
    const value = u64.read(this);
    if (value > MAX_COUNT) this.fail("LimitExceeded", "container entries");
    const count = Number(value);
    this.countEntries(count);
    return count;
  }

  finish(): void {
    if (this.#position !== this.#buffer.length) this.fail("TrailingBytes");
  }
}

/** Reads and writes one value in a frame. */
export interface Codec<T> {
  read(reader: Reader): T;
  write(writer: Writer, value: T): void;
}

/** Type described by a wire codec. */
export type Value<C> = C extends Codec<infer T> ? T : never;

/** Unsigned 32-bit integer. */
export const u32: Codec<number> = {
  read: (reader) => reader.unsigned32(),
  write(writer, value) {
    if (!Number.isInteger(value) || value < 0 || value > MAX_U32) {
      writer.fail("InvalidInteger", "u32");
    }
    writer.bytes(encodeULEB128(value));
  },
};

/** Unsigned 64-bit integer. */
export const u64: Codec<bigint> = {
  read(reader) {
    let value = 0n;
    for (let shift = 0n; shift < 64n; shift += 7n) {
      const byte = reader.tag();
      if ((shift > 0n && byte === 0) || (shift === 63n && byte > 1)) {
        reader.fail("InvalidInteger", "u64");
      }
      value |= BigInt(byte & 0x7f) << shift;
      if (byte < 0x80) return value;
    }
    return reader.fail("InvalidInteger", "u64");
  },
  write(writer, value) {
    if (typeof value !== "bigint" || value < 0n || value > MAX_U64) {
      writer.fail("InvalidInteger", "u64");
    }
    if (value <= MAX_U32) {
      u32.write(writer, Number(value));
      return;
    }
    while (value >= 0x80n) {
      writer.tag(Number(value & 0x7fn) | 0x80);
      value >>= 7n;
    }
    writer.tag(Number(value));
  },
};

/** Signed 64-bit integer carried as unsigned ZigZag. */
export const i64: Codec<bigint> = {
  read(reader) {
    const value = u64.read(reader);
    return (value >> 1n) ^ -(value & 1n);
  },
  write(writer, value) {
    if (
      typeof value !== "bigint" || value < -(1n << 63n) || value >= (1n << 63n)
    ) {
      writer.fail("InvalidInteger", "i64");
    }
    u64.write(writer, (value << 1n) ^ (value >> 63n));
  },
};

/** A one-byte zero or one. */
export const bool: Codec<boolean> = {
  read(reader) {
    const tag = reader.tag();
    if (tag > 1) reader.fail("UnknownTag", String(tag));
    return tag === 1;
  },
  write(writer, value) {
    if (typeof value !== "boolean") writer.fail("InvalidBoolean");
    writer.tag(value ? 1 : 0);
  },
};

/** An unprefixed fixed-width byte string. */
export function fixedBytes(width: number): Codec<Uint8Array> {
  return {
    read: (reader) => new Uint8Array(reader.bytes(width)),
    write(writer, value) {
      if (!(value instanceof Uint8Array) || value.length !== width) {
        writer.fail("InvalidBytes", `expected ${width} bytes`);
      }
      writer.bytes(value);
    },
  };
}

/** A length-prefixed byte string. */
export const blob: Codec<Uint8Array> = {
  read: (reader) => new Uint8Array(reader.blob()),
  write(writer, value) {
    if (!(value instanceof Uint8Array)) writer.fail("InvalidBytes");
    writer.blob(value);
  },
};

/** Decodes extended UTF-8 with bounded scratch storage for lone surrogates. */
function decodeWtf8(bytes: Uint8Array): string {
  const chunkSize = 4096;
  let codeUnits: Uint16Array | undefined;
  const parts: string[] = [];
  let highSurrogateEnd = -1;
  for (let start = 0; start < bytes.length;) {
    const boundary = Math.min(start + chunkSize, bytes.length);
    let end = boundary;
    // Start the next chunk at a UTF-8 leading byte, including for malformed input.
    while (end < bytes.length && (bytes[end] & 0xc0) === 0x80) {
      if (boundary - end === 3) throw new TypeError("Invalid UTF-8 sequence");
      end--;
    }
    let runStart = start;
    let written = 0;
    for (let i = start; i + 2 < end; i++) {
      if (bytes[i] !== 0xed) continue;
      const second = bytes[i + 1];
      const third = bytes[i + 2];
      if (second < 0xa0 || second > 0xbf || (third & 0xc0) !== 0x80) continue;
      const high = second < 0xb0;
      if (!high && i === highSurrogateEnd) {
        throw new TypeError("Surrogate pair encoded as two code points");
      }
      codeUnits ??= new Uint16Array(Math.min(bytes.length, chunkSize));
      if (i > runStart) {
        const run = utf8Decoder.decode(bytes.subarray(runStart, i));
        for (let j = 0; j < run.length; j++) {
          codeUnits[written++] = run.charCodeAt(j);
        }
      }
      codeUnits[written++] = 0xd000 | ((second & 0x3f) << 6) | (third & 0x3f);
      i += 2;
      runStart = i + 1;
      if (high) highSurrogateEnd = runStart;
    }
    const tail = utf8Decoder.decode(bytes.subarray(runStart, end));
    if (codeUnits !== undefined && written > 0) {
      for (let i = 0; i < tail.length; i++) {
        codeUnits[written++] = tail.charCodeAt(i);
      }
      // deno-lint-ignore cf-spread/no-spread-arguments -- each chunk holds at most 4096 code units
      parts.push(String.fromCharCode(...codeUnits.subarray(0, written)));
    } else {
      parts.push(tail);
    }
    start = end;
  }
  return parts.join("");
}

function textCodec(allowSurrogates: boolean): Codec<string> {
  return {
    read(reader) {
      const bytes = reader.blob();
      try {
        return allowSurrogates ? decodeWtf8(bytes) : utf8Decoder.decode(bytes);
      } catch {
        return reader.fail("InvalidText");
      }
    },
    write(writer, value) {
      if (
        typeof value !== "string" || (!allowSurrogates && !value.isWellFormed())
      ) writer.fail("InvalidText");
      if (value.length > writer.remaining) {
        writer.fail("LimitExceeded", "text bytes");
      }
      // Lone surrogates and UTF-8 replacement characters both take three bytes.
      const length = utf8ByteLength(value);
      const prefix = encodeULEB128(length);
      if (prefix.length + length > writer.remaining) {
        writer.fail("LimitExceeded", "text bytes");
      }
      writer.bytes(prefix);
      writer.bytes(
        allowSurrogates ? encodeWtf8(value) : utf8Encoder.encode(value),
      );
    },
  };
}

/** Executable text in canonical extended UTF-8. */
export const text = textCodec(true);

/** Diagnostic text in strict UTF-8. */
export const utf8 = textCodec(false);

function dataView(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

/** Big-endian binary64 with a single NaN encoding. */
export const number: Codec<number> = {
  read(reader) {
    const view = dataView(reader.bytes(8));
    const value = view.getFloat64(0);
    if (Number.isNaN(value) && view.getBigUint64(0) !== CANONICAL_NAN) {
      reader.fail("InvalidFloat", "non-canonical NaN");
    }
    return value;
  },
  write(writer, value) {
    if (typeof value !== "number") writer.fail("InvalidFloat");
    const bytes = new Uint8Array(8);
    const view = dataView(bytes);
    if (Number.isNaN(value)) view.setBigUint64(0, CANONICAL_NAN);
    else view.setFloat64(0, value);
    writer.bytes(bytes);
  },
};

/** Big-endian finite binary32, rounded to binary32 precision on input. */
export const component: Codec<number> = {
  read(reader) {
    const value = dataView(reader.bytes(4)).getFloat32(0);
    if (!Number.isFinite(value)) {
      reader.fail("InvalidFloat", "vector component");
    }
    return value;
  },
  write(writer, value) {
    if (typeof value !== "number" || !Number.isFinite(Math.fround(value))) {
      writer.fail("InvalidFloat", "vector component");
    }
    const bytes = new Uint8Array(4);
    dataView(bytes).setFloat32(0, value);
    writer.bytes(bytes);
  },
};

/** An option whose absent value is `undefined`. */
export function option<T>(item: Codec<T>): Codec<T | undefined> {
  return {
    read: (reader) => bool.read(reader) ? item.read(reader) : undefined,
    write(writer, value) {
      bool.write(writer, value !== undefined);
      if (value !== undefined) item.write(writer, value);
    },
  };
}

/** A length-prefixed sequence preserving input order. */
export function list<T>(item: Codec<T>): Codec<readonly T[]> {
  return {
    read: (reader) =>
      Array.from({ length: reader.count() }, () => item.read(reader)),
    write(writer, values) {
      writer.count(values.length);
      for (const value of values) item.write(writer, value);
    },
  };
}

function readOrdered<K>(
  reader: Reader,
  key: Codec<K>,
  readValue: (key: K) => void,
) {
  let previous: Uint8Array | undefined;
  const count = reader.count();
  for (let i = 0; i < count; i++) {
    const start = reader.position;
    const value = key.read(reader);
    const encoded = reader.view(start);
    if (previous && compareBytes(previous, encoded) >= 0) {
      reader.fail("UnorderedKey");
    }
    previous = encoded;
    readValue(value);
  }
}

function writeOrdered<K, V>(
  writer: Writer,
  count: number,
  entries: Iterable<readonly [K, V]>,
  key: Codec<K>,
  writeValue: (value: V) => void,
) {
  writer.count(count);
  let previous: Uint8Array | undefined;
  for (const [encoded, value] of writer.orderKeys(entries, key)) {
    if (previous && compareBytes(previous, encoded) >= 0) {
      writer.fail("UnorderedKey");
    }
    writer.bytes(encoded);
    writeValue(value);
    previous = encoded;
  }
}

/** A map ordered by complete encoded key bytes. */
export function map<K, V>(
  key: Codec<K>,
  item: Codec<V>,
): Codec<ReadonlyMap<K, V>> {
  return {
    read(reader) {
      const result = new Map<K, V>();
      readOrdered(reader, key, (value) => result.set(value, item.read(reader)));
      return result;
    },
    write(writer, values) {
      writeOrdered(
        writer,
        values.size,
        values,
        key,
        (value) => item.write(writer, value),
      );
    },
  };
}

/** A set ordered by complete encoded element bytes. */
export function set<T>(item: Codec<T>): Codec<ReadonlySet<T>> {
  return {
    read(reader) {
      const result = new Set<T>();
      readOrdered(reader, item, (value) => result.add(value));
      return result;
    },
    write(writer, values) {
      writeOrdered(writer, values.size, values.entries(), item, () => {});
    },
  };
}

/** Delays a recursive reference until it is traversed. */
export function lazy<T>(resolve: () => Codec<T>): Codec<T> {
  return {
    read: (reader) => resolve().read(reader),
    write: (writer, value) => resolve().write(writer, value),
  };
}

type Fields = Record<string, Codec<unknown>>;
type FieldValues<F extends Fields> = { readonly [K in keyof F]: Value<F[K]> };
type Cases = Record<string, readonly [tag: number, fields?: Fields]>;
type CaseValues<C extends Cases> = {
  [K in keyof C]:
    & { readonly variant: K }
    & (
      C[K] extends readonly [number, infer F extends Fields] ? FieldValues<F>
        : Record<never, never>
    );
}[keyof C];

function readFields(reader: Reader, fields: [string, Codec<unknown>][]) {
  const value: Record<string, unknown> = {};
  for (const [name, codec] of fields) value[name] = codec.read(reader);
  return value;
}

function writeFields(
  writer: Writer,
  fields: [string, Codec<unknown>][],
  value: Record<string, unknown>,
) {
  if (value === null || typeof value !== "object") writer.fail("InvalidRecord");
  for (const [name, codec] of fields) codec.write(writer, value[name]);
}

/** A record whose named fields appear in declaration order. */
export function record<F extends Fields>(schema: F): Codec<FieldValues<F>> {
  const fields = Object.entries(schema);
  return {
    read: (reader) =>
      reader.nested(() => readFields(reader, fields) as FieldValues<F>),
    write: (writer, value) =>
      writer.nested(() => writeFields(writer, fields, value)),
  };
}

/** A discriminated union whose variants carry explicit one-byte wire tags. */
export function tagged<const C extends Cases>(
  schema: C,
  validate?: (frame: Frame, value: CaseValues<C>) => void,
): Codec<CaseValues<C>> {
  const byName = new Map(
    Object.entries(schema).map(([variant, [tag, fields]]) => [
      variant,
      { variant, tag, fields: Object.entries(fields ?? {}) },
    ]),
  );
  const byTag = new Map(
    Array.from(byName.values(), (entry) => [entry.tag, entry]),
  );
  return {
    read: (reader) =>
      reader.nested(() => {
        const tag = reader.tag();
        const entry = byTag.get(tag) ?? reader.fail("UnknownTag", String(tag));
        const value = {
          variant: entry.variant,
          ...readFields(reader, entry.fields),
        } as CaseValues<C>;
        validate?.(reader, value);
        return value;
      }),
    write: (writer, value) =>
      writer.nested(() => {
        const entry = byName.get(String(value?.variant)) ??
          writer.fail("UnknownTag", String(value?.variant));
        writer.tag(entry.tag);
        writeFields(writer, entry.fields, value);
        validate?.(writer, value);
      }),
  };
}
