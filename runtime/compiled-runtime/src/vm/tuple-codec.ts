/**
 * Binary tuple codec (`CFT1` with 16-byte-per-slot directory) matching
 * `rust/core_types.rs` bit-for-bit, plus `ProjectionLayoutCache` for `O(1)`
 * schema-evolved column projection without tuple rewrites.
 */

import type {
  CapabilityRef,
  ColumnDescriptor,
  ColumnKind,
  ConfClassId,
  IntegRecordId,
  RelationId,
  RelationSchema,
  ScalarValue,
  SlotId,
  StoredTuple,
  TupleSlotMeta,
} from "../types.ts";

/** Empty interned integrity record identifier (`EMPTY_INTEG`). */
export const EMPTY_INTEG: IntegRecordId = 0;

/** Default bottom confidentiality class (`PUBLIC`). */
export const PUBLIC_CONF: ConfClassId = 0;

/** Canonical IEEE-754 quiet NaN bit pattern enforced across Rust and TS. */
export const CANONICAL_NAN_BITS = 0x7ff8_0000_0000_0000n;

const TUPLE_MAGIC_0 = 0x43; // 'C'
const TUPLE_MAGIC_1 = 0x46; // 'F'
const TUPLE_MAGIC_2 = 0x54; // 'T'
const TUPLE_MAGIC_3 = 0x31; // '1'
const TUPLE_HEADER_BYTES = 64;
const TUPLE_SLOT_ENTRY_BYTES = 16;

const TAG_NULL = 0;
const TAG_BOOL = 1;
const TAG_I64 = 2;
const TAG_F64 = 3;
const TAG_DECIMAL128 = 4;
const TAG_UTF8 = 5;
const TAG_BYTES = 6;
const TAG_CAP = 7;
const TAG_CRDT_TEXT = 8;

const FLAG_IS_ASCII = 0x01;
const FLAG_HAS_EXPIRY = 0x02;
const FLAG_BOOL_TRUE = 0x04;
const FLAG_HAS_SEQ_HI16 = 0x08;

const TEXT_ENCODER = new TextEncoder();
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true });

/** Exact 128-bit decimal representation (`mantissa * 10^-scale`). */
export interface Decimal128Value {
  /** Discriminant tag for `decimal128` scalar values. */
  readonly kind: "decimal128";

  /** Signed 128-bit integer mantissa. */
  readonly mantissa: bigint;

  /** Base-10 fractional digit count (`0..255`). */
  readonly scale: number;
}

/** Single decoded slot metadata and value read from a `CFT1` tuple. */
export interface DecodedTupleSlot {
  /** Slot metadata from the 16-byte directory entry. */
  readonly meta: TupleSlotMeta;

  /** Decoded slot value. */
  readonly value: ScalarValue;

  /** True when a `utf8` slot carried the `is_ascii` fast-path flag bit. */
  readonly isAscii: boolean;
}

/** Reader-side projection schema keyed by permanent `FieldUid`s. */
export interface ProjectionDescriptor {
  /** Stable numeric identifier for this reader projection layout. */
  readonly projectionId: number;

  /** Desired output columns in reader slot order. */
  readonly columns: readonly ColumnDescriptor[];
}

/** Result of projecting a stored binary tuple onto a reader layout. */
export interface ProjectedTuple {
  /** Owning relation identifier. */
  readonly relationId: RelationId;

  /** Canonical primary key string when decoded, or empty string on slot view. */
  readonly primaryKey: string;

  /** Projected slot metadata aligned with `readerProjection.columns`. */
  readonly slots: readonly TupleSlotMeta[];

  /** Projected scalar values aligned with `readerProjection.columns`. */
  readonly values: readonly ScalarValue[];
}

/** Canonicalizes any NaN `f64` to the single quiet NaN bit pattern. */
export function canonicalizeF64(value: number): number {
  return Number.isNaN(value) ? Number.NaN : value;
}

/** Returns `true` when every code unit in `text` is 7-bit ASCII (`<= 0x7f`). */
export function isAsciiString(text: string): boolean {
  for (let i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) > 0x7f) {
      return false;
    }
  }
  return true;
}

/** Growable little-endian binary writer shared across codec and VM wire frames. */
export class ByteWriter {
  #buf: Uint8Array;
  #view: DataView;
  #len = 0;

  /** Constructs an instance with an optional initial byte capacity. */
  constructor(initialCapacity = 256) {
    this.#buf = new Uint8Array(Math.max(16, initialCapacity));
    this.#view = new DataView(this.#buf.buffer);
  }

  /** Current byte length written to the buffer. */
  get length(): number {
    return this.#len;
  }

  /** Appends an unsigned 8-bit integer. */
  writeU8(v: number): void {
    this.#ensure(1);
    this.#buf[this.#len++] = v & 0xff;
  }

  /** Appends a little-endian unsigned 16-bit integer. */
  writeU16(v: number): void {
    this.#ensure(2);
    this.#view.setUint16(this.#len, v, true);
    this.#len += 2;
  }

  /** Appends a little-endian unsigned 32-bit integer. */
  writeU32(v: number): void {
    this.#ensure(4);
    this.#view.setUint32(this.#len, v >>> 0, true);
    this.#len += 4;
  }

  /** Appends a little-endian unsigned 64-bit integer. */
  writeU64(v: bigint | number): void {
    this.#ensure(8);
    this.#view.setBigUint64(this.#len, BigInt.asUintN(64, BigInt(v)), true);
    this.#len += 8;
  }

  /** Appends a little-endian signed 64-bit integer. */
  writeI64(v: bigint | number): void {
    this.#ensure(8);
    this.#view.setBigInt64(this.#len, BigInt.asIntN(64, BigInt(v)), true);
    this.#len += 8;
  }

  /** Appends a little-endian signed 128-bit integer. */
  writeI128(v: bigint): void {
    const unsigned = BigInt.asUintN(128, v);
    this.writeU64(BigInt.asUintN(64, unsigned));
    this.writeU64(BigInt.asUintN(64, unsigned >> 64n));
  }

  /** Appends a canonicalized little-endian IEEE-754 `f64`. */
  writeF64(v: number): void {
    this.#ensure(8);
    if (Number.isNaN(v)) {
      this.#view.setBigUint64(this.#len, CANONICAL_NAN_BITS, true);
    } else {
      this.#view.setFloat64(this.#len, v, true);
    }
    this.#len += 8;
  }

  /** Appends raw bytes without a length prefix. */
  writeRaw(bytes: Uint8Array): void {
    this.#ensure(bytes.length);
    this.#buf.set(bytes, this.#len);
    this.#len += bytes.length;
  }

  /** Appends a `u32` byte length prefix followed by `bytes`. */
  writeBytes(bytes: Uint8Array): void {
    this.writeU32(bytes.length);
    this.writeRaw(bytes);
  }

  /** Appends a `u32` byte length prefix followed by UTF-8 encoded `text`. */
  writeStr(text: string): void {
    this.writeBytes(TEXT_ENCODER.encode(text));
  }

  /** Overwrites a little-endian `u32` at an existing byte offset. */
  patchU32(offset: number, v: number): void {
    this.#view.setUint32(offset, v >>> 0, true);
  }

  /** Returns a tight copy of the written bytes. */
  toUint8Array(): Uint8Array {
    return this.#buf.slice(0, this.#len);
  }

  #ensure(needed: number): void {
    const required = this.#len + needed;
    if (required <= this.#buf.length) {
      return;
    }
    let nextCap = this.#buf.length * 2;
    while (nextCap < required) {
      nextCap *= 2;
    }
    const nextBuf = new Uint8Array(nextCap);
    nextBuf.set(this.#buf.subarray(0, this.#len));
    this.#buf = nextBuf;
    this.#view = new DataView(this.#buf.buffer);
  }
}

/** Bounds-checked little-endian binary reader matching `ByteWriter`. */
export class ByteReader {
  #bytes: Uint8Array;
  #view: DataView;
  #pos: number;

  /** Constructs an instance positioned at `offset` inside `bytes`. */
  constructor(bytes: Uint8Array, offset = 0) {
    if (offset < 0 || offset > bytes.length) {
      throw new Error(`Binary reader offset ${offset} out of bounds`);
    }
    this.#bytes = bytes;
    this.#view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.#pos = offset;
  }

  /** Current byte cursor inside the buffer. */
  get position(): number {
    return this.#pos;
  }

  /** Reads an unsigned 8-bit integer. */
  readU8(): number {
    this.#require(1);
    return this.#bytes[this.#pos++];
  }

  /** Reads a little-endian unsigned 16-bit integer. */
  readU16(): number {
    this.#require(2);
    const val = this.#view.getUint16(this.#pos, true);
    this.#pos += 2;
    return val;
  }

  /** Reads a little-endian unsigned 32-bit integer. */
  readU32(): number {
    this.#require(4);
    const val = this.#view.getUint32(this.#pos, true);
    this.#pos += 4;
    return val;
  }

  /** Reads a little-endian unsigned 64-bit integer. */
  readU64(): bigint {
    this.#require(8);
    const val = this.#view.getBigUint64(this.#pos, true);
    this.#pos += 8;
    return val;
  }

  /** Reads a little-endian signed 64-bit integer. */
  readI64(): bigint {
    this.#require(8);
    const val = this.#view.getBigInt64(this.#pos, true);
    this.#pos += 8;
    return val;
  }

  /** Reads a little-endian signed 128-bit integer. */
  readI128(): bigint {
    const lo = this.readU64();
    const hi = this.readU64();
    return BigInt.asIntN(128, (hi << 64n) | lo);
  }

  /** Reads a little-endian IEEE-754 `f64`, canonicalizing any NaN. */
  readF64(): number {
    this.#require(8);
    const val = this.#view.getFloat64(this.#pos, true);
    this.#pos += 8;
    return canonicalizeF64(val);
  }

  /** Reads a `u32`-length-prefixed byte slice. */
  readBytes(): Uint8Array {
    const len = this.readU32();
    this.#require(len);
    const slice = this.#bytes.slice(this.#pos, this.#pos + len);
    this.#pos += len;
    return slice;
  }

  /** Reads a `u32`-length-prefixed UTF-8 string. */
  readStr(): string {
    const len = this.readU32();
    this.#require(len);
    const slice = this.#bytes.subarray(this.#pos, this.#pos + len);
    this.#pos += len;
    return TEXT_DECODER.decode(slice);
  }

  #require(len: number): void {
    if (this.#pos + len > this.#bytes.length) {
      throw new Error(
        `Unexpected EOF at offset ${this.#pos}, needed ${len} bytes`,
      );
    }
  }
}

/** Writes a `CapabilityRef` payload into `w`. */
export function writeCapPayload(w: ByteWriter, cap: CapabilityRef): void {
  const rightCode = capRightToCode(cap.right);
  w.writeU8(rightCode);
  w.writeU32(cap.linkConfId);
  w.writeU32(cap.linkIntegId);
  w.writeStr(cap.handleId);
  w.writeStr(cap.targetSpaceDid);
  if (cap.grantId !== undefined) {
    w.writeU8(1);
    w.writeStr(cap.grantId);
  } else {
    w.writeU8(0);
  }
}

/** Reads a `CapabilityRef` payload from `r`. */
export function readCapPayload(r: ByteReader): CapabilityRef {
  const right = codeToCapRight(r.readU8());
  const linkConfId = r.readU32();
  const linkIntegId = r.readU32();
  const handleId = r.readStr();
  const targetSpaceDid = r.readStr();
  const hasGrant = r.readU8();
  let grantId: string | undefined;
  if (hasGrant === 1) {
    grantId = r.readStr();
  } else if (hasGrant !== 0) {
    throw new Error(`Invalid capability grant flag ${hasGrant}`);
  }
  return grantId !== undefined
    ? {
      kind: "cap",
      right,
      handleId,
      targetSpaceDid,
      grantId,
      linkConfId,
      linkIntegId,
    }
    : {
      kind: "cap",
      right,
      handleId,
      targetSpaceDid,
      linkConfId,
      linkIntegId,
    };
}

/** Maps a capability right string to its wire byte code. */
export function capRightToCode(right: CapabilityRef["right"]): number {
  switch (right) {
    case "compare":
      return 0;
    case "read":
      return 1;
    case "write":
      return 2;
    case "stream":
      return 3;
  }
}

/** Maps a capability right wire byte code to its string literal. */
export function codeToCapRight(code: number): CapabilityRef["right"] {
  switch (code) {
    case 0:
      return "compare";
    case 1:
      return "read";
    case 2:
      return "write";
    case 3:
      return "stream";
    default:
      throw new Error(`Invalid capability right code ${code}`);
  }
}

/** Type guard for `CapabilityRef` scalar objects. */
export function isCapabilityRef(value: unknown): value is CapabilityRef {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as { readonly kind?: unknown };
  return candidate.kind === "cap";
}

/** Type guard for `Decimal128Value` scalar objects. */
export function isDecimal128Value(value: unknown): value is Decimal128Value {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as { readonly kind?: unknown };
  return candidate.kind === "decimal128";
}

/** Encodes a logical tuple into `CFT1` binary format with a 16B slot directory. */
export function encodeBinaryTuple(
  tuple: Omit<StoredTuple, "encodedBytes">,
  columns?: readonly ColumnDescriptor[],
): Uint8Array {
  if (tuple.slots.length !== tuple.values.length) {
    throw new Error(
      `Tuple slots (${tuple.slots.length}) and values (${tuple.values.length}) length mismatch`,
    );
  }
  if (tuple.slots.length > 0xffff) {
    throw new Error(`Tuple slot count ${tuple.slots.length} exceeds u16 max`);
  }

  const slotCount = tuple.slots.length;
  const dirBytes = slotCount * TUPLE_SLOT_ENTRY_BYTES;
  let headerFlags = 0;
  if (tuple.issuerDid !== undefined) {
    headerFlags |= 0x01;
  }
  if (tuple.writerPlanHash !== undefined) {
    headerFlags |= 0x02;
  }

  const w = new ByteWriter(TUPLE_HEADER_BYTES + dirBytes + 64);
  w.writeU8(TUPLE_MAGIC_0);
  w.writeU8(TUPLE_MAGIC_1);
  w.writeU8(TUPLE_MAGIC_2);
  w.writeU8(TUPLE_MAGIC_3);
  w.writeU32(tuple.relationId);
  w.writeU32(tuple.descriptorId);
  w.writeU16(slotCount);
  w.writeU16(headerFlags);
  w.writeU32(tuple.header.declaredConfId);
  w.writeU32(tuple.header.declaredIntegId);
  w.writeU32(tuple.header.derivedConfId);
  w.writeU32(tuple.header.derivedIntegId);
  w.writeU32(tuple.header.shapeConfId);
  w.writeU32(tuple.header.linkCarriedConfId);
  w.writeU64(BigInt(tuple.createdSeq));
  w.writeU64(BigInt(tuple.updatedSeq));
  w.writeU32(tuple.opIdx);
  const metaOffsetPos = w.length;
  w.writeU32(0);

  const dirStart = w.length;
  for (let i = 0; i < dirBytes; i++) {
    w.writeU8(0);
  }

  for (let idx = 0; idx < slotCount; idx++) {
    const meta = tuple.slots[idx];
    const val = tuple.values[idx];
    const colKind = columns?.[idx]?.kind;
    const seqBig = BigInt(meta.lastSlotWriteSeq);
    const hasSeqHi16 = seqBig > 0xffff_ffffn;
    const hasExpiry = meta.expiryEpochSec !== undefined;

    let flags = 0;
    if (hasSeqHi16) {
      flags |= FLAG_HAS_SEQ_HI16;
    }
    if (hasExpiry) {
      flags |= FLAG_HAS_EXPIRY;
    }

    const classified = classifySlotValue(val, colKind);
    if (classified.tag === TAG_BOOL && classified.boolVal) {
      flags |= FLAG_BOOL_TRUE;
    }
    if (classified.tag === TAG_UTF8 && classified.isAscii) {
      flags |= FLAG_IS_ASCII;
    }

    const needsArena = hasSeqHi16 ||
      hasExpiry ||
      (classified.tag !== TAG_NULL && classified.tag !== TAG_BOOL);

    let payloadOffsetOrInline = 0;
    if (needsArena) {
      payloadOffsetOrInline = w.length;
      if (payloadOffsetOrInline > 0x00ff_ffff) {
        throw new Error("Tuple payload exceeds 24-bit directory offset space");
      }
      if (hasSeqHi16) {
        w.writeU16(Number((seqBig >> 32n) & 0xffffn));
      }
      if (meta.expiryEpochSec !== undefined) {
        w.writeU64(BigInt(meta.expiryEpochSec));
      }
      writeClassifiedSlotArena(w, classified);
    } else if (classified.tag === TAG_BOOL && classified.boolVal) {
      payloadOffsetOrInline = 1;
    }

    const entryPos = dirStart + idx * TUPLE_SLOT_ENTRY_BYTES;
    const tagFlagsAndOffset = ((classified.tag & 0x0f) << 28) |
      ((flags & 0x0f) << 24) |
      (payloadOffsetOrInline & 0x00ff_ffff);
    w.patchU32(entryPos, meta.confId);
    w.patchU32(entryPos + 4, meta.integId);
    w.patchU32(entryPos + 8, Number(seqBig & 0xffff_ffffn));
    w.patchU32(entryPos + 12, tagFlagsAndOffset >>> 0);
  }

  const metaOffset = w.length;
  w.patchU32(metaOffsetPos, metaOffset);
  w.writeStr(tuple.primaryKey);
  if (tuple.issuerDid !== undefined) {
    w.writeStr(tuple.issuerDid);
  }
  if (tuple.writerPlanHash !== undefined) {
    w.writeStr(tuple.writerPlanHash);
  }

  return w.toUint8Array();
}

/**
 * Reads a single `slotId` from `encodedBytes` in `O(1)` time without scanning
 * preceding variable-length slots.
 */
export function readBinaryTupleSlot(
  encodedBytes: Uint8Array,
  slotId: SlotId,
): DecodedTupleSlot {
  if (encodedBytes.length < TUPLE_HEADER_BYTES) {
    throw new Error("Tuple buffer shorter than 64-byte header");
  }
  if (
    encodedBytes[0] !== TUPLE_MAGIC_0 ||
    encodedBytes[1] !== TUPLE_MAGIC_1 ||
    encodedBytes[2] !== TUPLE_MAGIC_2 ||
    encodedBytes[3] !== TUPLE_MAGIC_3
  ) {
    throw new Error("Invalid CFT1 tuple magic header");
  }
  const view = new DataView(
    encodedBytes.buffer,
    encodedBytes.byteOffset,
    encodedBytes.byteLength,
  );
  const slotCount = view.getUint16(12, true);
  if (slotId < 0 || slotId >= slotCount) {
    throw new Error(
      `Tuple slotId ${slotId} out of bounds (slotCount=${slotCount})`,
    );
  }

  const dirOff = TUPLE_HEADER_BYTES + slotId * TUPLE_SLOT_ENTRY_BYTES;
  if (dirOff + TUPLE_SLOT_ENTRY_BYTES > encodedBytes.length) {
    throw new Error("Tuple directory truncated");
  }

  const confId = view.getUint32(dirOff, true);
  const integId = view.getUint32(dirOff + 4, true);
  const writeSeqLo32 = view.getUint32(dirOff + 8, true);
  const tagFlagsAndOffset = view.getUint32(dirOff + 12, true);

  const tag = (tagFlagsAndOffset >>> 28) & 0x0f;
  const flags = (tagFlagsAndOffset >>> 24) & 0x0f;
  const offsetOrInline = tagFlagsAndOffset & 0x00ff_ffff;

  const hasSeqHi16 = (flags & FLAG_HAS_SEQ_HI16) !== 0;
  const hasExpiry = (flags & FLAG_HAS_EXPIRY) !== 0;
  const needsArena = hasSeqHi16 ||
    hasExpiry ||
    (tag !== TAG_NULL && tag !== TAG_BOOL);

  const r = new ByteReader(encodedBytes, needsArena ? offsetOrInline : 0);
  let lastSlotWriteSeq = writeSeqLo32;
  if (hasSeqHi16) {
    const hi16 = BigInt(r.readU16());
    lastSlotWriteSeq = Number((hi16 << 32n) | BigInt(writeSeqLo32));
  }
  const expiryEpochSec = hasExpiry ? Number(r.readU64()) : undefined;

  let isAscii = false;
  let value: ScalarValue;
  switch (tag) {
    case TAG_NULL:
      value = null;
      break;
    case TAG_BOOL:
      value = (flags & FLAG_BOOL_TRUE) !== 0 ||
        (!needsArena && offsetOrInline !== 0);
      break;
    case TAG_I64:
      value = r.readI64();
      break;
    case TAG_F64:
      value = r.readF64();
      break;
    case TAG_DECIMAL128: {
      const mantissa = r.readI128();
      const scale = r.readU8();
      value = { kind: "decimal128", mantissa, scale } satisfies Decimal128Value;
      break;
    }
    case TAG_UTF8:
      isAscii = (flags & FLAG_IS_ASCII) !== 0;
      value = r.readStr();
      break;
    case TAG_BYTES:
      value = r.readBytes();
      break;
    case TAG_CAP:
      value = readCapPayload(r);
      break;
    case TAG_CRDT_TEXT:
      value = r.readStr();
      break;
    default:
      throw new Error(`Unknown tuple slot tag ${tag}`);
  }

  const meta: TupleSlotMeta = expiryEpochSec !== undefined
    ? { slotId, confId, integId, lastSlotWriteSeq, expiryEpochSec }
    : { slotId, confId, integId, lastSlotWriteSeq };

  return { meta, value, isAscii };
}

/** Decodes a complete `CFT1` binary tuple into a `StoredTuple`. */
export function decodeBinaryTuple(encodedBytes: Uint8Array): StoredTuple {
  if (encodedBytes.length < TUPLE_HEADER_BYTES) {
    throw new Error("Tuple buffer shorter than 64-byte header");
  }
  if (
    encodedBytes[0] !== TUPLE_MAGIC_0 ||
    encodedBytes[1] !== TUPLE_MAGIC_1 ||
    encodedBytes[2] !== TUPLE_MAGIC_2 ||
    encodedBytes[3] !== TUPLE_MAGIC_3
  ) {
    throw new Error("Invalid CFT1 tuple magic header");
  }

  const hr = new ByteReader(encodedBytes, 4);
  const relationId = hr.readU32();
  const descriptorId = hr.readU32();
  const slotCount = hr.readU16();
  const headerFlags = hr.readU16();
  const declaredConfId = hr.readU32();
  const declaredIntegId = hr.readU32();
  const derivedConfId = hr.readU32();
  const derivedIntegId = hr.readU32();
  const shapeConfId = hr.readU32();
  const linkCarriedConfId = hr.readU32();
  const createdSeq = Number(hr.readU64());
  const updatedSeq = Number(hr.readU64());
  const opIdx = hr.readU32();
  const metaOffset = hr.readU32();

  const slots: TupleSlotMeta[] = [];
  const values: ScalarValue[] = [];
  for (let slotId = 0; slotId < slotCount; slotId++) {
    const decoded = readBinaryTupleSlot(encodedBytes, slotId);
    slots.push(decoded.meta);
    values.push(decoded.value);
  }

  const mr = new ByteReader(encodedBytes, metaOffset);
  const primaryKey = mr.readStr();
  const issuerDid = (headerFlags & 0x01) !== 0 ? mr.readStr() : undefined;
  const writerPlanHash = (headerFlags & 0x02) !== 0 ? mr.readStr() : undefined;

  const base: StoredTuple = {
    relationId,
    descriptorId,
    primaryKey,
    createdSeq,
    opIdx,
    updatedSeq,
    header: {
      declaredConfId,
      declaredIntegId,
      derivedConfId,
      derivedIntegId,
      shapeConfId,
      linkCarriedConfId,
    },
    slots,
    values,
    encodedBytes,
    ...(issuerDid !== undefined ? { issuerDid } : {}),
    ...(writerPlanHash !== undefined ? { writerPlanHash } : {}),
  };
  return base;
}

/**
 * Caches `(writerDescriptorId, readerProjectionId) -> Int32Array` slot maps
 * keyed by permanent `FieldUid`s for `O(1)` schema-evolution projection.
 */
export class ProjectionLayoutCache {
  #cache = new Map<number, Map<number, Int32Array>>();

  /** Returns the cached `Int32Array` slot mapping, building it on miss. */
  getOrBuildSlotMap(
    writerSchema: Pick<RelationSchema, "descriptorId" | "columns">,
    readerProjection: ProjectionDescriptor,
  ): Int32Array {
    let byProj = this.#cache.get(writerSchema.descriptorId);
    if (byProj !== undefined) {
      const hit = byProj.get(readerProjection.projectionId);
      if (hit !== undefined) {
        return hit;
      }
    } else {
      byProj = new Map<number, Int32Array>();
      this.#cache.set(writerSchema.descriptorId, byProj);
    }

    const writerByUid = new Map<number, number>();
    for (const col of writerSchema.columns) {
      writerByUid.set(col.fieldUid, col.slotId);
    }

    const slotMap = new Int32Array(readerProjection.columns.length);
    for (let i = 0; i < readerProjection.columns.length; i++) {
      const targetUid = readerProjection.columns[i].fieldUid;
      const writerSlotId = writerByUid.get(targetUid);
      slotMap[i] = writerSlotId !== undefined ? writerSlotId : -1;
    }

    byProj.set(readerProjection.projectionId, slotMap);
    return slotMap;
  }

  /**
   * Projects a `StoredTuple` or raw `CFT1` bytes onto `readerProjection` in
   * `O(readerColumns.length)` time without rewriting stored tuple bytes.
   */
  projectTuple(
    tupleOrBytes: StoredTuple | Uint8Array,
    writerSchema: Pick<RelationSchema, "descriptorId" | "columns">,
    readerProjection: ProjectionDescriptor,
  ): ProjectedTuple {
    const slotMap = this.getOrBuildSlotMap(writerSchema, readerProjection);
    const outSlots: TupleSlotMeta[] = [];
    const outValues: ScalarValue[] = [];

    if (tupleOrBytes instanceof Uint8Array) {
      const view = new DataView(
        tupleOrBytes.buffer,
        tupleOrBytes.byteOffset,
        tupleOrBytes.byteLength,
      );
      const relationId = view.getUint32(4, true);
      const metaOffset = view.getUint32(60, true);
      const primaryKey = new ByteReader(tupleOrBytes, metaOffset).readStr();

      for (let i = 0; i < readerProjection.columns.length; i++) {
        const readerCol = readerProjection.columns[i];
        const writerSlot = slotMap[i];
        if (writerSlot >= 0) {
          const decoded = readBinaryTupleSlot(tupleOrBytes, writerSlot);
          outSlots.push(decoded.meta);
          outValues.push(decoded.value);
        } else {
          outSlots.push({
            slotId: readerCol.slotId,
            confId: readerCol.declaredConfId ?? PUBLIC_CONF,
            integId: EMPTY_INTEG,
            lastSlotWriteSeq: 0,
          });
          outValues.push(readerCol.defaultValue ?? null);
        }
      }
      return {
        relationId,
        primaryKey,
        slots: outSlots,
        values: outValues,
      };
    }

    for (let i = 0; i < readerProjection.columns.length; i++) {
      const readerCol = readerProjection.columns[i];
      const writerSlot = slotMap[i];
      if (writerSlot >= 0) {
        outSlots.push(tupleOrBytes.slots[writerSlot]);
        outValues.push(tupleOrBytes.values[writerSlot]);
      } else {
        outSlots.push({
          slotId: readerCol.slotId,
          confId: readerCol.declaredConfId ?? PUBLIC_CONF,
          integId: EMPTY_INTEG,
          lastSlotWriteSeq: 0,
        });
        outValues.push(readerCol.defaultValue ?? null);
      }
    }
    return {
      relationId: tupleOrBytes.relationId,
      primaryKey: tupleOrBytes.primaryKey,
      slots: outSlots,
      values: outValues,
    };
  }
}

type ClassifiedSlot =
  | { readonly tag: typeof TAG_NULL }
  | { readonly tag: typeof TAG_BOOL; readonly boolVal: boolean }
  | { readonly tag: typeof TAG_I64; readonly num: bigint }
  | { readonly tag: typeof TAG_F64; readonly num: number }
  | {
    readonly tag: typeof TAG_DECIMAL128;
    readonly mantissa: bigint;
    readonly scale: number;
  }
  | {
    readonly tag: typeof TAG_UTF8;
    readonly text: string;
    readonly isAscii: boolean;
  }
  | { readonly tag: typeof TAG_BYTES; readonly bytes: Uint8Array }
  | { readonly tag: typeof TAG_CAP; readonly cap: CapabilityRef }
  | { readonly tag: typeof TAG_CRDT_TEXT; readonly text: string };

function classifySlotValue(
  val: ScalarValue,
  colKind?: ColumnKind,
): ClassifiedSlot {
  if (val === null) {
    return { tag: TAG_NULL };
  }
  if (typeof val === "boolean") {
    return { tag: TAG_BOOL, boolVal: val };
  }
  if (colKind === "decimal128" || isDecimal128Value(val)) {
    return parseDecimal128(val);
  }
  if (colKind === "i64" || typeof val === "bigint") {
    if (typeof val !== "bigint" && typeof val !== "number") {
      throw new Error("Expected bigint or integer number for i64 slot");
    }
    return { tag: TAG_I64, num: BigInt.asIntN(64, BigInt(val)) };
  }
  if (colKind === "f64" || typeof val === "number") {
    if (typeof val !== "number") {
      throw new Error("Expected number for f64 slot");
    }
    return { tag: TAG_F64, num: canonicalizeF64(val) };
  }
  if (colKind === "crdtText") {
    if (typeof val !== "string") {
      throw new Error("Expected string for crdtText slot");
    }
    return { tag: TAG_CRDT_TEXT, text: val };
  }
  if (typeof val === "string") {
    return { tag: TAG_UTF8, text: val, isAscii: isAsciiString(val) };
  }
  if (val instanceof Uint8Array) {
    return { tag: TAG_BYTES, bytes: val };
  }
  if (isCapabilityRef(val)) {
    return { tag: TAG_CAP, cap: val };
  }
  throw new Error(`Unsupported tuple slot value: ${typeof val}`);
}

function parseDecimal128(
  val: ScalarValue,
): {
  readonly tag: typeof TAG_DECIMAL128;
  readonly mantissa: bigint;
  readonly scale: number;
} {
  if (isDecimal128Value(val)) {
    return {
      tag: TAG_DECIMAL128,
      mantissa: BigInt.asIntN(128, BigInt(val.mantissa)),
      scale: val.scale & 0xff,
    };
  }
  if (typeof val === "bigint") {
    return {
      tag: TAG_DECIMAL128,
      mantissa: BigInt.asIntN(128, val),
      scale: 0,
    };
  }
  if (typeof val === "string") {
    const dot = val.indexOf(".");
    if (dot === -1) {
      return {
        tag: TAG_DECIMAL128,
        mantissa: BigInt.asIntN(128, BigInt(val)),
        scale: 0,
      };
    }
    const whole = val.slice(0, dot);
    const frac = val.slice(dot + 1);
    return {
      tag: TAG_DECIMAL128,
      mantissa: BigInt.asIntN(128, BigInt(`${whole}${frac}`)),
      scale: frac.length & 0xff,
    };
  }
  throw new Error("Expected Decimal128Value, bigint, or decimal string");
}

function writeClassifiedSlotArena(
  w: ByteWriter,
  classified: ClassifiedSlot,
): void {
  switch (classified.tag) {
    case TAG_NULL:
    case TAG_BOOL:
      break;
    case TAG_I64:
      w.writeI64(classified.num);
      break;
    case TAG_F64:
      w.writeF64(classified.num);
      break;
    case TAG_DECIMAL128:
      w.writeI128(classified.mantissa);
      w.writeU8(classified.scale);
      break;
    case TAG_UTF8:
      w.writeStr(classified.text);
      break;
    case TAG_BYTES:
      w.writeBytes(classified.bytes);
      break;
    case TAG_CAP:
      writeCapPayload(w, classified.cap);
      break;
    case TAG_CRDT_TEXT:
      w.writeStr(classified.text);
      break;
  }
}
