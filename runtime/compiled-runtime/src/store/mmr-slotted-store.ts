/**
 * Single-WAL BLAKE3 Merkle Mountain Range (`MMR`) and 4-tier materialized
 * `TupleStore` (`MmrSlottedTupleStore`), together with the shared `BLAKE3-LtHash`
 * accumulator, `SlottedPageArena`, `TimingNormalizedCas`, `CrdtTextSidecar`,
 * and enclave AEAD hash-chained page persistence.
 */

import { join } from "@std/path";

import { blake3 } from "@noble/hashes/blake3.js";

import type {
  CapabilityRef,
  CommitWaveInput,
  CommitWaveResult,
  ConfClassId,
  ContentDigest,
  EgressOutcomeRecord,
  IntegRecordId,
  RelationId,
  RelationSchema,
  ScalarValue,
  SeqNo,
  SlotId,
  StagedOutboxIntent,
  StoredTuple,
  TupleStore,
  UserSeqNo,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import {
  ByteReader,
  ByteWriter,
  decodeBinaryTuple,
  encodeBinaryTuple,
  isCapabilityRef,
} from "../vm/mod.ts";

const TEXT_ENCODER = new TextEncoder();
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true });

const LTHASH_LANES = 1024;
const LTHASH_BYTES = LTHASH_LANES * 2;
const WAL_HEADER_BYTES = 128;
const WAL_MAGIC = [0x43, 0x46, 0x57, 0x31] as const; // "CFW1"
const SLOTTED_PAGE_BYTES = 16 * 1024;
const SLOTTED_PAGE_HEADER_BYTES = 16;
const SLOTTED_SLOT_ENTRY_BYTES = 4;
const SLOTTED_MAGIC = [0x43, 0x46, 0x53, 0x50] as const; // "CFSP"
const ENCLAVE_PAGE_MAGIC = [0x43, 0x46, 0x45, 0x50] as const; // "CFEP"
const CHECKPOINT_MAGIC = [0x43, 0x46, 0x43, 0x50] as const; // "CFCP"
const GOV_MAGIC = [0x43, 0x46, 0x47, 0x56] as const; // "CFGV"
const TIER1_MAX_BYTES = 128;
const TIER2_MAX_BYTES = SLOTTED_PAGE_BYTES;
const ZERO_MAC_32 = new Uint8Array(32);

/** Error thrown when an enclave-encrypted disk page fails MAC or rollback checks. */
export class EnclavePageAuthenticationError extends Error {
  /** Constructs an instance describing the authentication or rollback failure. */
  constructor(message: string) {
    super(message);
    this.name = "EnclavePageAuthenticationError";
  }
}

/** Converts a byte buffer to lowercase hexadecimal. */
export function bytesToHex(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

/** Decodes a lowercase/uppercase hexadecimal string into bytes. */
export function hexToBytes(hex: string): Uint8Array {
  if (hex.length % 2 !== 0) {
    throw new Error(`Invalid hex string length ${hex.length}`);
  }
  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i++) {
    const byte = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
    if (Number.isNaN(byte)) {
      throw new Error(`Invalid hex character at byte index ${i}`);
    }
    out[i] = byte;
  }
  return out;
}

function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) {
    diff |= a[i] ^ b[i];
  }
  return diff === 0;
}

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function collectCapHandlesFromValue(
  value: ScalarValue | unknown,
  out: Set<string>,
): void {
  if (isCapabilityRef(value)) {
    out.add((value as CapabilityRef).handleId);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) {
      collectCapHandlesFromValue(item, out);
    }
    return;
  }
  if (isPlainRecord(value) && !(value instanceof Uint8Array)) {
    for (const field of Object.values(value)) {
      collectCapHandlesFromValue(field, out);
    }
  }
}

/**
 * Extracts every `CapabilityRef.handleId` present in `tuple.values` (including
 * nested arrays and objects) in deterministic sorted order.
 */
export function extractCapHandleIds(tuple: StoredTuple): readonly string[] {
  const handles = new Set<string>();
  for (const val of tuple.values) {
    collectCapHandlesFromValue(val, handles);
  }
  return [...handles].sort();
}

/**
 * Ensures `tuple` has populated `CFT1` `encodedBytes`, encoding on demand when
 * `tuple.encodedBytes` is empty.
 */
export function ensureTupleEncoded(
  tuple: StoredTuple,
  schema?: RelationSchema,
): Uint8Array {
  if (tuple.encodedBytes.length > 0) {
    return tuple.encodedBytes;
  }
  return encodeBinaryTuple(tuple, schema?.columns);
}

/**
 * Encodes the canonical element representation `(partitionTag, relationId,
 * primaryKey, encodedBytes)` hashed by `Blake3LtHash`.
 */
export function encodeLtHashElement(
  partitionTag: string,
  relationId: RelationId,
  primaryKey: string,
  encodedBytes: Uint8Array,
): Uint8Array {
  const w = new ByteWriter(32 + primaryKey.length + encodedBytes.length);
  w.writeStr(partitionTag);
  w.writeU32(relationId);
  w.writeStr(primaryKey);
  w.writeBytes(encodedBytes);
  return w.toUint8Array();
}

/**
 * Deterministic 2,048-byte (`1,024 * u16`) homomorphic `BLAKE3-LtHash`
 * accumulator matching `rust/lthash.rs` and `WasmLtHashAccumulator`.
 */
export class Blake3LtHash {
  #lanes: Uint16Array;

  /** Constructs an instance initialized from optional 2,048-byte lane state. */
  constructor(initialBytes?: Uint8Array) {
    this.#lanes = new Uint16Array(LTHASH_LANES);
    if (initialBytes !== undefined) {
      this.loadBytes(initialBytes);
    }
  }

  //
  // Instance members
  //

  /** Adds `canonicalBytes` via wrapping little-endian `u16` lane addition. */
  addElement(canonicalBytes: Uint8Array): void {
    this.#applyElement(canonicalBytes, true);
  }

  /** Removes `canonicalBytes` via wrapping little-endian `u16` subtraction. */
  removeElement(canonicalBytes: Uint8Array): void {
    this.#applyElement(canonicalBytes, false);
  }

  /** Serializes the 1,024 `u16` lanes into a 2,048-byte little-endian buffer. */
  exportBytes(): Uint8Array {
    const out = new Uint8Array(LTHASH_BYTES);
    const view = new DataView(out.buffer);
    for (let i = 0; i < LTHASH_LANES; i++) {
      view.setUint16(i * 2, this.#lanes[i], true);
    }
    return out;
  }

  /** Replaces the 1,024 `u16` lanes from a 2,048-byte little-endian buffer. */
  loadBytes(stateBytes: Uint8Array): void {
    if (stateBytes.length !== LTHASH_BYTES) {
      throw new Error(
        `LtHash state must be ${LTHASH_BYTES} bytes, got ${stateBytes.length}`,
      );
    }
    const view = new DataView(
      stateBytes.buffer,
      stateBytes.byteOffset,
      stateBytes.byteLength,
    );
    for (let i = 0; i < LTHASH_LANES; i++) {
      this.#lanes[i] = view.getUint16(i * 2, true);
    }
  }

  /** Resets all 1,024 lanes to zero. */
  reset(): void {
    this.#lanes.fill(0);
  }

  /** Returns the 32-byte BLAKE3 digest of the 2,048-byte accumulator state. */
  digestBytes(): Uint8Array {
    return blake3(this.exportBytes(), { dkLen: 32 });
  }

  /** Returns the lowercase hexadecimal BLAKE3 digest of the accumulator. */
  digestHex(): string {
    return bytesToHex(this.digestBytes());
  }

  #applyElement(canonicalBytes: Uint8Array, add: boolean): void {
    const xof = blake3(canonicalBytes, { dkLen: LTHASH_BYTES });
    if (add) {
      for (let i = 0; i < LTHASH_LANES; i++) {
        const delta = xof[i * 2] | (xof[i * 2 + 1] << 8);
        this.#lanes[i] = (this.#lanes[i] + delta) & 0xffff;
      }
    } else {
      for (let i = 0; i < LTHASH_LANES; i++) {
        const delta = xof[i * 2] | (xof[i * 2 + 1] << 8);
        this.#lanes[i] = (this.#lanes[i] - delta) & 0xffff;
      }
    }
  }
}

/**
 * Append-only BLAKE3 Merkle Mountain Range (`MMR`) maintaining `O(log N)`
 * peaks and `O(log N)` root calculation without rescanning historical log rows.
 */
export class Blake3Mmr {
  #peaks: (Uint8Array | undefined)[] = [];
  #leafCount = 0;

  /** Constructs an empty or pre-loaded `Blake3Mmr` accumulator. */
  constructor(leafCount = 0, serializedPeaks?: Uint8Array) {
    if (serializedPeaks !== undefined) {
      this.loadState(leafCount, serializedPeaks);
    } else {
      this.#leafCount = leafCount;
    }
  }

  //
  // Instance members
  //

  /** Number of leaves appended to the MMR. */
  get leafCount(): number {
    return this.#leafCount;
  }

  /** Appends one raw leaf payload and merges full sibling subtrees. */
  appendLeaf(leafPayload: Uint8Array): Uint8Array {
    const leafInput = new Uint8Array(1 + leafPayload.length);
    leafInput[0] = 0x00;
    leafInput.set(leafPayload, 1);
    let cur: Uint8Array = blake3(leafInput, { dkLen: 32 });
    let height = 0;
    while (this.#peaks[height] !== undefined) {
      const left = this.#peaks[height]!;
      this.#peaks[height] = undefined;
      cur = hashMmrNode(left, cur);
      height += 1;
    }
    this.#peaks[height] = cur;
    this.#leafCount += 1;
    return cur;
  }

  /** Bags all non-empty peaks right-to-left into a 32-byte MMR root. */
  rootBytes(): Uint8Array {
    const active: Uint8Array[] = [];
    for (let h = this.#peaks.length - 1; h >= 0; h--) {
      const p = this.#peaks[h];
      if (p !== undefined) {
        active.push(p);
      }
    }
    if (active.length === 0) {
      return blake3(new Uint8Array(0), { dkLen: 32 });
    }
    let acc = active[active.length - 1];
    for (let i = active.length - 2; i >= 0; i--) {
      acc = hashMmrNode(active[i], acc);
    }
    return acc;
  }

  /** Returns the lowercase hexadecimal 32-byte MMR root. */
  rootHex(): string {
    return bytesToHex(this.rootBytes());
  }

  /** Exports `(height, 32B peak)` entries into a compact binary blob. */
  exportPeaks(): Uint8Array {
    const w = new ByteWriter(128);
    let count = 0;
    for (const p of this.#peaks) {
      if (p !== undefined) count += 1;
    }
    w.writeU32(count);
    for (let h = 0; h < this.#peaks.length; h++) {
      const p = this.#peaks[h];
      if (p !== undefined) {
        w.writeU32(h);
        w.writeRaw(p);
      }
    }
    return w.toUint8Array();
  }

  /** Restores MMR state from `leafCount` and `exportPeaks()` bytes. */
  loadState(leafCount: number, serializedPeaks: Uint8Array): void {
    this.#peaks = [];
    this.#leafCount = leafCount;
    if (serializedPeaks.length === 0) {
      return;
    }
    const r = new ByteReader(serializedPeaks);
    const count = r.readU32();
    for (let i = 0; i < count; i++) {
      const height = r.readU32();
      const peak = new Uint8Array(32);
      for (let b = 0; b < 32; b++) {
        peak[b] = r.readU8();
      }
      this.#peaks[height] = peak;
    }
  }
}

function hashMmrNode(left: Uint8Array, right: Uint8Array): Uint8Array {
  const buf = new Uint8Array(1 + 32 + 32);
  buf[0] = 0x01;
  buf.set(left, 1);
  buf.set(right, 33);
  return blake3(buf, { dkLen: 32 });
}

/** Builds the canonical MMR leaf payload for one committed wave. */
export function encodeWaveMmrLeaf(
  spaceDid: string,
  committedSeq: number,
  wave: CommitWaveInput,
  schemaLookup: (relationId: RelationId) => RelationSchema | undefined,
): Uint8Array {
  const w = new ByteWriter(256);
  w.writeStr(spaceDid);
  if (wave.partition.kind === "space") {
    w.writeStr("space");
  } else {
    w.writeStr(`user:${wave.partition.ownerDid}`);
  }
  w.writeU64(committedSeq);
  w.writeStr(wave.eventId);
  w.writeStr(wave.actorDid);
  w.writeF64(wave.timeSec);
  w.writeU32(wave.deltas.length);
  for (const delta of wave.deltas) {
    w.writeU8(delta.weight === 1 ? 1 : 2);
    w.writeU32(delta.tuple.relationId);
    w.writeStr(delta.tuple.primaryKey);
    w.writeBytes(
      ensureTupleEncoded(delta.tuple, schemaLookup(delta.tuple.relationId)),
    );
  }
  w.writeU32(wave.stagedOutboxIntents.length);
  for (const intent of wave.stagedOutboxIntents) {
    w.writeStr(intent.outboxId);
    w.writeU64(committedSeq);
    w.writeStr(intent.sinkName);
    w.writeStr(intent.destination);
    w.writeStr(intent.valueDigest);
    w.writeStr(intent.payloadText);
    w.writeStr(intent.idempotencyKey);
    w.writeU32(intent.payloadConfId);
    w.writeU32(intent.payloadIntegId);
    w.writeStr(intent.consumedGrantId ?? "");
  }
  if (wave.egressOutcome !== undefined) {
    w.writeU8(1);
    w.writeStr(wave.egressOutcome.outboxId);
    w.writeU64(wave.egressOutcome.stagedAtSeq);
    w.writeU64(committedSeq);
    w.writeStr(wave.egressOutcome.status);
    w.writeStr(wave.egressOutcome.destination);
    w.writeStr(wave.egressOutcome.valueDigest);
  } else {
    w.writeU8(0);
  }
  return w.toUint8Array();
}

/** Handle identifying a tuple slot inside {@link SlottedPageArena}. */
export interface SlottedHandle {
  /** Zero-based page index inside the arena. */
  readonly pageId: number;

  /** Slot index inside the page's slot directory. */
  readonly slotIdx: number;

  /** Byte length of the currently stored tuple payload. */
  readonly byteLength: number;
}

/** Instrumentation counters reported by {@link SlottedPageArena}. */
export interface SlottedArenaStats {
  /** Number of allocated 16 KB slotted pages. */
  readonly pageCount: number;

  /** Number of in-place scalar/same-capacity updates performed. */
  readonly inPlaceUpdates: number;

  /** Total bytes copied during updates and inserts. */
  readonly bytesCopied: number;

  /** Bytes avoided by diff-patching in-place updates rather than full copies. */
  readonly bytesSaved: number;
}

interface SlottedPage {
  readonly pageId: number;
  generation: number;
  slotCount: number;
  freeEnd: number;
  readonly bytes: Uint8Array;
  readonly view: DataView;
}

/**
 * Tier-2 `16 KB` slotted-page arena (`128 B .. 16 KB`) with a 4-byte-per-slot
 * offset/length directory supporting in-place diff-patching so updating a
 * scalar column inside a large tuple does not copy an unchanged `4 KB` body.
 */
export class SlottedPageArena {
  readonly #pages: SlottedPage[] = [];
  #inPlaceUpdates = 0;
  #bytesCopied = 0;
  #bytesSaved = 0;

  //
  // Instance members
  //

  /** Current arena instrumentation statistics. */
  get stats(): SlottedArenaStats {
    return {
      pageCount: this.#pages.length,
      inPlaceUpdates: this.#inPlaceUpdates,
      bytesCopied: this.#bytesCopied,
      bytesSaved: this.#bytesSaved,
    };
  }

  /** Inserts or updates `bytes` in a 16 KB page, patching in place if it fits. */
  put(existing: SlottedHandle | undefined, bytes: Uint8Array): SlottedHandle {
    if (bytes.length > TIER2_MAX_BYTES) {
      throw new RangeError(
        `SlottedPageArena entry (${bytes.length} B) exceeds 16 KB page limit`,
      );
    }
    if (existing !== undefined) {
      const page = this.#pages[existing.pageId];
      if (page !== undefined && existing.slotIdx < page.slotCount) {
        const dirOff = SLOTTED_PAGE_HEADER_BYTES +
          existing.slotIdx * SLOTTED_SLOT_ENTRY_BYTES;
        const slotOffset = page.view.getUint16(dirOff, true);
        const slotCapacity = page.view.getUint16(dirOff + 2, true);
        if (slotOffset > 0 && bytes.length <= slotCapacity) {
          this.#patchInPlace(page, dirOff, slotOffset, slotCapacity, bytes);
          return {
            pageId: page.pageId,
            slotIdx: existing.slotIdx,
            byteLength: bytes.length,
          };
        }
        // Mark old slot tombstoned before allocating new space.
        page.view.setUint16(dirOff + 2, 0, true);
      }
    }

    const page = this.#findOrCreatePageFor(bytes.length);
    const slotIdx = page.slotCount;
    const dirEnd = SLOTTED_PAGE_HEADER_BYTES +
      (slotIdx + 1) * SLOTTED_SLOT_ENTRY_BYTES;
    const dataOffset = page.freeEnd - bytes.length;
    if (dataOffset < dirEnd) {
      throw new Error("SlottedPageArena page free space calculation mismatch");
    }
    page.bytes.set(bytes, dataOffset);
    this.#bytesCopied += bytes.length;

    const dirOff = SLOTTED_PAGE_HEADER_BYTES +
      slotIdx * SLOTTED_SLOT_ENTRY_BYTES;
    page.view.setUint16(dirOff, dataOffset, true);
    page.view.setUint16(dirOff + 2, bytes.length, true);
    page.slotCount += 1;
    page.freeEnd = dataOffset;
    page.generation += 1;
    this.#writePageHeader(page);
    return {
      pageId: page.pageId,
      slotIdx,
      byteLength: bytes.length,
    };
  }

  /** Reads the stored bytes for `handle`. */
  get(handle: SlottedHandle): Uint8Array {
    const page = this.#pages[handle.pageId];
    if (page === undefined || handle.slotIdx >= page.slotCount) {
      throw new Error(
        `Invalid SlottedHandle (page=${handle.pageId}, slot=${handle.slotIdx})`,
      );
    }
    const dirOff = SLOTTED_PAGE_HEADER_BYTES +
      handle.slotIdx * SLOTTED_SLOT_ENTRY_BYTES;
    const slotOffset = page.view.getUint16(dirOff, true);
    const slotLen = page.view.getUint16(dirOff + 2, true);
    if (slotOffset === 0 || slotLen === 0) {
      throw new Error("Attempted to read deleted SlottedHandle");
    }
    return page.bytes.slice(slotOffset, slotOffset + slotLen);
  }

  /** Marks `handle` deleted inside its slotted page. */
  delete(handle: SlottedHandle): void {
    const page = this.#pages[handle.pageId];
    if (page === undefined || handle.slotIdx >= page.slotCount) {
      return;
    }
    const dirOff = SLOTTED_PAGE_HEADER_BYTES +
      handle.slotIdx * SLOTTED_SLOT_ENTRY_BYTES;
    page.view.setUint16(dirOff, 0, true);
    page.view.setUint16(dirOff + 2, 0, true);
    page.generation += 1;
    this.#writePageHeader(page);
  }

  /** Exports all live 16 KB pages `(pageId, generation, bytes)`. */
  exportPages(): readonly {
    readonly pageId: number;
    readonly generation: number;
    readonly bytes: Uint8Array;
  }[] {
    return this.#pages.map((p) => {
      this.#writePageHeader(p);
      return {
        pageId: p.pageId,
        generation: p.generation,
        bytes: p.bytes.slice(),
      };
    });
  }

  /** Restores all 16 KB pages from a checkpoint snapshot. */
  loadPages(
    pages: readonly {
      readonly pageId: number;
      readonly generation: number;
      readonly bytes: Uint8Array;
    }[],
  ): void {
    this.#pages.length = 0;
    for (const p of pages) {
      if (p.bytes.length !== SLOTTED_PAGE_BYTES) {
        throw new Error(
          `Expected ${SLOTTED_PAGE_BYTES}-byte slotted page, got ${p.bytes.length}`,
        );
      }
      if (
        p.bytes[0] !== SLOTTED_MAGIC[0] ||
        p.bytes[1] !== SLOTTED_MAGIC[1] ||
        p.bytes[2] !== SLOTTED_MAGIC[2] ||
        p.bytes[3] !== SLOTTED_MAGIC[3]
      ) {
        throw new Error("Invalid slotted page magic header");
      }
      const copy = p.bytes.slice();
      const view = new DataView(copy.buffer);
      const slotCount = view.getUint16(12, true);
      const freeEnd = view.getUint16(14, true);
      this.#pages[p.pageId] = {
        pageId: p.pageId,
        generation: p.generation,
        slotCount,
        freeEnd,
        bytes: copy,
        view,
      };
    }
  }

  /** Clears all pages and resets stats. */
  clear(): void {
    this.#pages.length = 0;
    this.#inPlaceUpdates = 0;
    this.#bytesCopied = 0;
    this.#bytesSaved = 0;
  }

  #patchInPlace(
    page: SlottedPage,
    dirOff: number,
    slotOffset: number,
    oldLen: number,
    newBytes: Uint8Array,
  ): void {
    const compareLen = oldLen < newBytes.length ? oldLen : newBytes.length;
    let firstDiff = 0;
    while (
      firstDiff < compareLen &&
      page.bytes[slotOffset + firstDiff] === newBytes[firstDiff]
    ) {
      firstDiff += 1;
    }

    if (oldLen === newBytes.length) {
      let lastDiff = newBytes.length;
      while (
        lastDiff > firstDiff &&
        page.bytes[slotOffset + lastDiff - 1] === newBytes[lastDiff - 1]
      ) {
        lastDiff -= 1;
      }
      const patchLen = lastDiff - firstDiff;
      if (patchLen > 0) {
        page.bytes.set(
          newBytes.subarray(firstDiff, lastDiff),
          slotOffset + firstDiff,
        );
      }
      this.#inPlaceUpdates += 1;
      this.#bytesCopied += patchLen;
      this.#bytesSaved += newBytes.length - patchLen;
    } else {
      const tailLen = newBytes.length - firstDiff;
      if (tailLen > 0) {
        page.bytes.set(newBytes.subarray(firstDiff), slotOffset + firstDiff);
      }
      page.view.setUint16(dirOff + 2, newBytes.length, true);
      this.#inPlaceUpdates += 1;
      this.#bytesCopied += tailLen;
      this.#bytesSaved += firstDiff;
    }
    page.generation += 1;
    this.#writePageHeader(page);
  }

  #findOrCreatePageFor(payloadLen: number): SlottedPage {
    const needed = payloadLen + SLOTTED_SLOT_ENTRY_BYTES;
    for (const page of this.#pages) {
      const dirEnd = SLOTTED_PAGE_HEADER_BYTES +
        page.slotCount * SLOTTED_SLOT_ENTRY_BYTES;
      if (page.freeEnd - dirEnd >= needed) {
        return page;
      }
    }
    const pageId = this.#pages.length;
    const bytes = new Uint8Array(SLOTTED_PAGE_BYTES);
    const view = new DataView(bytes.buffer);
    const page: SlottedPage = {
      pageId,
      generation: 1,
      slotCount: 0,
      freeEnd: SLOTTED_PAGE_BYTES,
      bytes,
      view,
    };
    this.#writePageHeader(page);
    this.#pages.push(page);
    return page;
  }

  #writePageHeader(page: SlottedPage): void {
    page.bytes[0] = SLOTTED_MAGIC[0];
    page.bytes[1] = SLOTTED_MAGIC[1];
    page.bytes[2] = SLOTTED_MAGIC[2];
    page.bytes[3] = SLOTTED_MAGIC[3];
    page.view.setUint32(4, page.pageId, true);
    page.view.setUint32(8, page.generation, true);
    page.view.setUint16(12, page.slotCount, true);
    page.view.setUint16(14, page.freeEnd, true);
  }
}

/** In-memory CAS label binding entry tracked by {@link TimingNormalizedCas}. */
export interface CasLabelBinding {
  /** Content-addressed BLAKE3 digest (`blake3:<hex>`). */
  readonly digest: ContentDigest;

  /** Confidentiality class governing derived visibility of this blob. */
  readonly confId: ConfClassId;

  /** Declared confidentiality class also constraining visibility. */
  readonly declaredConfId: ConfClassId;

  /** Byte length of the stored blob. */
  readonly byteLength: number;

  /** Active reference count in the materialized state. */
  refCount: number;
}

/** Instrumentation counters for {@link TimingNormalizedCas}. */
export interface TimingNormalizedCasStats {
  /** Number of RAM-only `casLabelBindings` checks performed. */
  readonly ramLookups: number;

  /** Number of disk VFS reads performed after passing RAM confidentiality check. */
  readonly diskReads: number;

  /** Number of blobs staged, synced, and linked onto disk. */
  readonly blobsStaged: number;

  /** Number of duplicate staged blobs discarded after sync. */
  readonly duplicateDiscards: number;
}

/**
 * Tier-3 content-addressed blob store (`> 16 KB`) implementing CFC §17.4–17.6:
 * checks an in-memory `casLabelBindings` map purely in RAM before touching disk
 * VFS, and stages + `fdatasync`s new blobs before atomic link-or-discard.
 */
export class TimingNormalizedCas {
  readonly #casDir: string;
  readonly #bindings = new Map<ContentDigest, CasLabelBinding>();
  #ramLookups = 0;
  #diskReads = 0;
  #blobsStaged = 0;
  #duplicateDiscards = 0;

  /** Constructs an instance backed by directory `casDir`. */
  constructor(casDir: string) {
    this.#casDir = casDir;
    Deno.mkdirSync(this.#casDir, { recursive: true });
  }

  //
  // Instance members
  //

  /** Current RAM-only label bindings indexed by `ContentDigest`. */
  get bindings(): ReadonlyMap<ContentDigest, CasLabelBinding> {
    return this.#bindings;
  }

  /** Instrumentation counters for RAM checks, disk reads, and staging. */
  get stats(): TimingNormalizedCasStats {
    return {
      ramLookups: this.#ramLookups,
      diskReads: this.#diskReads,
      blobsStaged: this.#blobsStaged,
      duplicateDiscards: this.#duplicateDiscards,
    };
  }

  /**
   * Stages `bytes` to a temporary file, calls `syncDataSync()`, and either
   * atomically links into `cas/<hex>.blob` or discards if already bound.
   */
  stageAndCommitBlob(
    bytes: Uint8Array,
    confId: ConfClassId,
    declaredConfId: ConfClassId = confId,
  ): ContentDigest {
    const hex = bytesToHex(blake3(bytes, { dkLen: 32 }));
    const digest: ContentDigest = `blake3:${hex}`;
    const finalPath = join(this.#casDir, `${hex}.blob`);
    const stagePath = join(
      this.#casDir,
      `stage-${hex}-${crypto.randomUUID()}.tmp`,
    );

    const tmpFile = Deno.openSync(stagePath, {
      write: true,
      createNew: true,
    });
    try {
      let written = 0;
      while (written < bytes.length) {
        written += tmpFile.writeSync(bytes.subarray(written));
      }
      tmpFile.syncDataSync();
    } finally {
      tmpFile.close();
    }

    const existing = this.#bindings.get(digest);
    if (existing !== undefined) {
      Deno.removeSync(stagePath);
      existing.refCount += 1;
      this.#duplicateDiscards += 1;
      return digest;
    }

    let alreadyOnDisk = false;
    try {
      Deno.statSync(finalPath);
      alreadyOnDisk = true;
    } catch (err) {
      if (!(err instanceof Deno.errors.NotFound)) {
        Deno.removeSync(stagePath);
        throw err;
      }
    }

    if (alreadyOnDisk) {
      Deno.removeSync(stagePath);
      this.#duplicateDiscards += 1;
    } else {
      Deno.renameSync(stagePath, finalPath);
      this.#blobsStaged += 1;
    }

    this.#bindings.set(digest, {
      digest,
      confId,
      declaredConfId,
      byteLength: bytes.length,
      refCount: 1,
    });
    return digest;
  }

  /**
   * Checks `casLabelBindings` purely in RAM before touching disk VFS. Returns
   * `true` iff `digest` is bound and both `confId` and `declaredConfId` can
   * flow to `callerConfId`.
   */
  canAccessInRam(
    digest: ContentDigest,
    callerConfId: ConfClassId,
    canFlow: (srcConfId: ConfClassId, dstConfId: ConfClassId) => boolean,
  ): boolean {
    this.#ramLookups += 1;
    const binding = this.#bindings.get(digest);
    if (binding === undefined) {
      return false;
    }
    return (
      canFlow(binding.confId, callerConfId) &&
      canFlow(binding.declaredConfId, callerConfId)
    );
  }

  /**
   * Reads a CAS blob only after passing the RAM-first `casLabelBindings`
   * confidentiality check; unauthorized or missing digests never touch disk VFS.
   */
  readBlob(
    digest: ContentDigest,
    callerConfId: ConfClassId,
    canFlow: (srcConfId: ConfClassId, dstConfId: ConfClassId) => boolean,
  ): Uint8Array | undefined {
    if (!this.canAccessInRam(digest, callerConfId, canFlow)) {
      return undefined;
    }
    const hex = digest.startsWith("blake3:") ? digest.slice(7) : digest;
    this.#diskReads += 1;
    return Deno.readFileSync(join(this.#casDir, `${hex}.blob`));
  }

  /** Reads a CAS blob for internal store materialization. */
  readBlobInternal(digest: ContentDigest): Uint8Array {
    const binding = this.#bindings.get(digest);
    if (binding === undefined) {
      throw new Error(`Missing CAS binding for ${digest}`);
    }
    const hex = digest.startsWith("blake3:") ? digest.slice(7) : digest;
    this.#diskReads += 1;
    return Deno.readFileSync(join(this.#casDir, `${hex}.blob`));
  }

  /** Restores RAM label bindings from checkpoint metadata. */
  loadBindings(entries: readonly CasLabelBinding[]): void {
    this.#bindings.clear();
    for (const entry of entries) {
      this.#bindings.set(entry.digest, { ...entry });
    }
  }

  /** Exports RAM label bindings for checkpoint serialization. */
  exportBindings(): readonly CasLabelBinding[] {
    return [...this.#bindings.values()].map((b) => ({ ...b }));
  }

  /** Clears in-memory label bindings on cold park. */
  clearMemory(): void {
    this.#bindings.clear();
  }
}

/** Unique CRDT span identifier (`actorDid:lamport` plus optional split suffix). */
export interface CrdtOpId {
  /** Authoring actor DID. */
  readonly actorDid: string;

  /** Monotonic Lamport clock at operation creation. */
  readonly lamport: number;

  /** Character offset inside a split parent span (`0` for unsplit root). */
  readonly offset: number;
}

/** Stable point anchor bound to an immutable CRDT character node. */
export interface CrdtPointAnchor {
  /** Target span identifier key, or `null` for document start. */
  readonly spanKey: string | null;

  /** Character offset inside the anchored span. */
  readonly charOffset: number;

  /** Affinity when insertions land at the exact anchored boundary. */
  readonly bias: "left" | "right";
}

/** Stable range anchor `[start, end]` surviving concurrent edits. */
export interface CrdtRangeAnchor {
  /** Start boundary point anchor. */
  readonly start: CrdtPointAnchor;

  /** End boundary point anchor. */
  readonly end: CrdtPointAnchor;
}

/** Contiguous span sharing the same CFC integrity record (§14.4.8). */
export interface CrdtIntegrityRun {
  /** Inclusive UTF-16 start offset in the materialized text. */
  readonly startOffset: number;

  /** Exclusive UTF-16 end offset in the materialized text. */
  readonly endOffset: number;

  /** Integrity record attached to every character in this span run. */
  readonly integId: IntegRecordId;

  /** Substring covered by this integrity run. */
  readonly text: string;
}

/** Append-only CRDT text edit operation. */
export type CrdtTextOp =
  | {
    readonly kind: "insert";
    readonly opId: CrdtOpId;
    readonly afterSpanKey: string | null;
    readonly text: string;
    readonly integId: IntegRecordId;
  }
  | {
    readonly kind: "delete";
    readonly opId: CrdtOpId;
    readonly targetSpanKey: string;
    readonly length: number;
  };

interface CrdtSpanNode {
  readonly spanKey: string;
  readonly opId: CrdtOpId;
  readonly afterSpanKey: string | null;
  text: string;
  deleted: boolean;
  readonly integId: IntegRecordId;
}

function formatOpKey(opId: CrdtOpId): string {
  return `${opId.actorDid}:${opId.lamport}:${opId.offset}`;
}

function compareOpIdsDesc(a: CrdtOpId, b: CrdtOpId): number {
  if (a.lamport !== b.lamport) {
    return b.lamport - a.lamport;
  }
  if (a.actorDid !== b.actorDid) {
    return a.actorDid > b.actorDid ? -1 : 1;
  }
  return b.offset - a.offset;
}

/**
 * Tier-4 `crdtText` document sidecar (§14.4.8) with an append-only span
 * op-log, materialized UTF-8 text, stable point/range anchors surviving
 * concurrent edits, uniform column confidentiality, and per-span integrity runs.
 */
export class CrdtTextSidecar {
  readonly #columnConfId: ConfClassId;
  readonly #spans: CrdtSpanNode[] = [];
  readonly #opLog: CrdtTextOp[] = [];
  #lamportClock = 0;

  /** Constructs an instance enforcing uniform `columnConfId` across all spans. */
  constructor(columnConfId: ConfClassId) {
    this.#columnConfId = columnConfId;
  }

  //
  // Instance members
  //

  /** Uniform confidentiality class applied to the entire `crdtText` column. */
  get columnConfId(): ConfClassId {
    return this.#columnConfId;
  }

  /** Current materialized string across all non-deleted spans. */
  get text(): string {
    let out = "";
    for (const span of this.#spans) {
      if (!span.deleted) {
        out += span.text;
      }
    }
    return out;
  }

  /** Append-only CRDT operation log. */
  get ops(): readonly CrdtTextOp[] {
    return this.#opLog;
  }

  /** Inserts `text` at character `offset` with per-span `integId`. */
  insertAt(
    offset: number,
    text: string,
    actorDid: string,
    integId: IntegRecordId,
  ): CrdtTextOp {
    if (text.length === 0) {
      throw new Error("CrdtTextSidecar.insertAt requires non-empty text");
    }
    const { afterSpanKey } = this.#splitAtOffset(offset);
    this.#lamportClock += 1;
    const opId: CrdtOpId = {
      actorDid,
      lamport: this.#lamportClock,
      offset: 0,
    };
    const op: CrdtTextOp = {
      kind: "insert",
      opId,
      afterSpanKey,
      text,
      integId,
    };
    this.applyRemoteOp(op);
    return op;
  }

  /** Deletes `length` visible characters starting at character `offset`. */
  deleteRange(
    offset: number,
    length: number,
    actorDid: string,
  ): readonly CrdtTextOp[] {
    if (length <= 0) return [];
    this.#splitAtOffset(offset + length);
    const { rightIndex } = this.#splitAtOffset(offset);
    const ops: CrdtTextOp[] = [];
    let remaining = length;
    let idx = rightIndex;
    while (idx < this.#spans.length && remaining > 0) {
      const span = this.#spans[idx];
      if (!span.deleted) {
        const take = Math.min(remaining, span.text.length);
        this.#lamportClock += 1;
        const op: CrdtTextOp = {
          kind: "delete",
          opId: { actorDid, lamport: this.#lamportClock, offset: 0 },
          targetSpanKey: span.spanKey,
          length: take,
        };
        this.applyRemoteOp(op);
        ops.push(op);
        remaining -= take;
      }
      idx += 1;
    }
    return ops;
  }

  /** Applies an append-only local or replicated {@link CrdtTextOp}. */
  applyRemoteOp(op: CrdtTextOp): void {
    this.#opLog.push(op);
    if (op.opId.lamport > this.#lamportClock) {
      this.#lamportClock = op.opId.lamport;
    }
    if (op.kind === "delete") {
      const target = this.#spans.find((s) => s.spanKey === op.targetSpanKey);
      if (target !== undefined) {
        target.deleted = true;
      }
      return;
    }

    const spanKey = formatOpKey(op.opId);
    if (this.#spans.some((s) => s.spanKey === spanKey)) {
      return;
    }

    let insertIdx = 0;
    if (op.afterSpanKey !== null) {
      const parentIdx = this.#spans.findIndex(
        (s) => s.spanKey === op.afterSpanKey,
      );
      if (parentIdx === -1) {
        throw new Error(
          `Missing parent CRDT span ${op.afterSpanKey} for insert ${spanKey}`,
        );
      }
      insertIdx = parentIdx + 1;
    }

    // RGA sibling resolution: higher `(lamport, actorDid)` sorts earlier.
    while (insertIdx < this.#spans.length) {
      const existing = this.#spans[insertIdx];
      if (existing.afterSpanKey !== op.afterSpanKey) {
        break;
      }
      if (compareOpIdsDesc(op.opId, existing.opId) < 0) {
        break;
      }
      insertIdx += 1;
    }

    this.#spans.splice(insertIdx, 0, {
      spanKey,
      opId: op.opId,
      afterSpanKey: op.afterSpanKey,
      text: op.text,
      deleted: false,
      integId: op.integId,
    });
  }

  /** Creates a stable point anchor at current character `offset`. */
  createPointAnchor(
    offset: number,
    bias: "left" | "right" = "right",
  ): CrdtPointAnchor {
    let cursor = 0;
    let lastVisible: CrdtSpanNode | undefined;
    for (const span of this.#spans) {
      if (span.deleted) continue;
      if (offset === 0 && bias === "left") {
        return { spanKey: span.spanKey, charOffset: 0, bias };
      }
      const end = cursor + span.text.length;
      if (
        (bias === "left" && offset < end) ||
        (bias === "right" && offset <= end && offset > cursor) ||
        (offset === 0 && cursor === 0)
      ) {
        return {
          spanKey: span.spanKey,
          charOffset: Math.max(0, offset - cursor),
          bias,
        };
      }
      lastVisible = span;
      cursor = end;
    }
    if (lastVisible !== undefined) {
      return {
        spanKey: lastVisible.spanKey,
        charOffset: lastVisible.text.length,
        bias,
      };
    }
    return { spanKey: null, charOffset: 0, bias };
  }

  /** Resolves a point anchor back to its current character offset. */
  resolvePointAnchor(anchor: CrdtPointAnchor): number {
    if (anchor.spanKey === null) {
      return 0;
    }
    const splitPrefix = `${anchor.spanKey}#`;
    let cursor = 0;
    for (const span of this.#spans) {
      if (
        span.spanKey === anchor.spanKey ||
        span.spanKey.startsWith(splitPrefix)
      ) {
        const subOffset = span.opId.offset;
        const spanEndOffset = subOffset + span.text.length;
        const withinSpan = anchor.charOffset >= subOffset &&
          anchor.charOffset <= spanEndOffset;
        const skipsToRightSibling = anchor.bias === "right" &&
          span.text.length > 0 &&
          anchor.charOffset === spanEndOffset &&
          this.#spans.some(
            (other) =>
              other !== span &&
              (other.spanKey === anchor.spanKey ||
                other.spanKey.startsWith(splitPrefix)) &&
              other.opId.offset === anchor.charOffset,
          );
        if (withinSpan && !skipsToRightSibling) {
          if (span.deleted) {
            return cursor;
          }
          return cursor + (anchor.charOffset - subOffset);
        }
      }
      if (!span.deleted) {
        cursor += span.text.length;
      }
    }
    return cursor;
  }

  /** Creates a stable range anchor spanning `[startOffset, endOffset]`. */
  createRangeAnchor(
    startOffset: number,
    endOffset: number,
  ): CrdtRangeAnchor {
    return {
      start: this.createPointAnchor(startOffset, "right"),
      end: this.createPointAnchor(endOffset, "left"),
    };
  }

  /** Resolves a range anchor to current `[start, end]` offsets. */
  resolveRangeAnchor(
    range: CrdtRangeAnchor,
  ): { readonly start: number; readonly end: number } {
    const start = this.resolvePointAnchor(range.start);
    const end = this.resolvePointAnchor(range.end);
    return { start, end: end < start ? start : end };
  }

  /**
   * Returns coalesced contiguous per-span integrity runs across the
   * materialized text (§14.4.8).
   */
  integrityRuns(): readonly CrdtIntegrityRun[] {
    const runs: CrdtIntegrityRun[] = [];
    let offset = 0;
    for (const span of this.#spans) {
      if (span.deleted || span.text.length === 0) continue;
      const prev = runs[runs.length - 1];
      if (prev !== undefined && prev.integId === span.integId) {
        runs[runs.length - 1] = {
          startOffset: prev.startOffset,
          endOffset: offset + span.text.length,
          integId: prev.integId,
          text: prev.text + span.text,
        };
      } else {
        runs.push({
          startOffset: offset,
          endOffset: offset + span.text.length,
          integId: span.integId,
          text: span.text,
        });
      }
      offset += span.text.length;
    }
    return runs;
  }

  #splitAtOffset(offset: number): {
    readonly afterSpanKey: string | null;
    readonly rightIndex: number;
  } {
    let cursor = 0;
    let lastVisibleKey: string | null = null;
    for (let i = 0; i < this.#spans.length; i++) {
      const span = this.#spans[i];
      if (span.deleted) continue;
      const end = cursor + span.text.length;
      if (offset <= cursor) {
        return { afterSpanKey: lastVisibleKey, rightIndex: i };
      }
      if (offset < end) {
        const splitPos = offset - cursor;
        const leftText = span.text.slice(0, splitPos);
        const rightText = span.text.slice(splitPos);
        const rightOpId: CrdtOpId = {
          actorDid: span.opId.actorDid,
          lamport: span.opId.lamport,
          offset: span.opId.offset + splitPos,
        };
        const rightKey = `${span.spanKey}#${rightOpId.offset}`;
        span.text = leftText;
        this.#spans.splice(i + 1, 0, {
          spanKey: rightKey,
          opId: rightOpId,
          afterSpanKey: span.spanKey,
          text: rightText,
          deleted: false,
          integId: span.integId,
        });
        return { afterSpanKey: span.spanKey, rightIndex: i + 1 };
      }
      lastVisibleKey = span.spanKey;
      cursor = end;
    }
    return { afterSpanKey: lastVisibleKey, rightIndex: this.#spans.length };
  }
}

/** Configuration options for {@link MmrSlottedTupleStore}. */
export interface MmrSlottedTupleStoreOptions {
  /** Space DID hosted by this store instance. */
  readonly spaceDid: string;

  /** Directory holding WAL segments, checkpoints, CAS blobs, and governance log. */
  readonly storeDir: string;

  /** Optional 32-byte enclave key enabling AEAD hash-chained page persistence. */
  readonly enclaveKey?: Uint8Array;
}

type MaterializedSlot =
  | {
    readonly tier: 1;
    readonly bytes: Uint8Array;
    readonly createdSeq: SeqNo;
    readonly updatedSeq: SeqNo;
    readonly opIdx: number;
  }
  | {
    readonly tier: 2;
    readonly handle: SlottedHandle;
    readonly createdSeq: SeqNo;
    readonly updatedSeq: SeqNo;
    readonly opIdx: number;
  }
  | {
    readonly tier: 3;
    readonly digest: ContentDigest;
    readonly createdSeq: SeqNo;
    readonly updatedSeq: SeqNo;
    readonly opIdx: number;
  };

interface HistoryVersionEntry {
  readonly replacedAtSeq: SeqNo;
  readonly wasAbsent: boolean;
  readonly encodedBytes: Uint8Array;
}

interface AspectPostingEntry {
  readonly seq: SeqNo;
  readonly opIdx: number;
  readonly weight: 1 | -1;
  readonly encodedBytes: Uint8Array;
}

interface DecodedWalFrame {
  readonly partitionKind: "space" | "user";
  readonly walSeq: number;
  readonly committedSeq: number;
  readonly frameHash: Uint8Array;
  readonly wave: CommitWaveInput;
}

/**
 * Single-WAL BLAKE3 MMR + 4-tier materialized `TupleStore` supporting
 * `128`-byte hash-chained WAL segments, `SlottedPageArena`, `TimingNormalizedCas`,
 * `CrdtTextSidecar`, and enclave AEAD hash-chained page persistence.
 */
export class MmrSlottedTupleStore implements TupleStore {
  readonly #spaceDid: string;
  readonly #storeDir: string;
  readonly #walPath: string;
  readonly #govPath: string;
  readonly #checkpointPath: string;
  readonly #enclaveKey: Uint8Array | undefined;

  #walFile: Deno.FsFile | undefined;
  #parkedCold = false;
  #closed = false;

  #headSeq = 0;
  #appliedCheckpointSeq = 0;
  #appliedCheckpointWalOffset = 0;
  #historyFloorSeq = 0;
  #walSeq = 0;
  #walByteOffset = 0;
  #lastFrameHash: Uint8Array = new Uint8Array(32);
  #checkpointGeneration = 0;
  #lastCheckpointTailMac: Uint8Array = new Uint8Array(32);

  readonly #ltHash = new Blake3LtHash();
  readonly #mmr = new Blake3Mmr();
  readonly #arena = new SlottedPageArena();
  readonly #cas: TimingNormalizedCas;
  readonly #crdtSidecars = new Map<string, CrdtTextSidecar>();

  readonly #schemas = new Map<RelationId, RelationSchema>();
  readonly #userSeqHeads = new Map<string, UserSeqNo>();
  readonly #cur = new Map<RelationId, Map<string, MaterializedSlot>>();
  readonly #userCur = new Map<
    string,
    Map<RelationId, Map<string, Uint8Array>>
  >();
  readonly #refin = new Map<RelationId, Map<string, Set<string>>>();
  readonly #rowCapCache = new Map<string, readonly string[]>();
  readonly #aspectPostings = new Map<RelationId, AspectPostingEntry[]>();
  readonly #hist = new Map<string, HistoryVersionEntry[]>();
  readonly #outbox = new Map<string, StagedOutboxIntent>();
  readonly #egress = new Map<string, EgressOutcomeRecord>();
  readonly #mat = new Map<
    string,
    { readonly atSeq: SeqNo; readonly payload: Uint8Array }
  >();

  /** Constructs or reopens an `MmrSlottedTupleStore` inside `options.storeDir`. */
  constructor(options: MmrSlottedTupleStoreOptions) {
    if (options.enclaveKey !== undefined && options.enclaveKey.length !== 32) {
      throw new RangeError(
        `enclaveKey must be 32 bytes, got ${options.enclaveKey.length}`,
      );
    }
    this.#spaceDid = options.spaceDid;
    this.#storeDir = options.storeDir;
    this.#walPath = join(this.#storeDir, "wal.seg0");
    this.#govPath = join(this.#storeDir, "governance.bin");
    this.#checkpointPath = join(this.#storeDir, "checkpoint.bin");
    this.#enclaveKey = options.enclaveKey?.slice();

    Deno.mkdirSync(this.#storeDir, { recursive: true });
    this.#cas = new TimingNormalizedCas(join(this.#storeDir, "cas"));
    this.#openAndRecover();
  }

  //
  // Instance members
  //

  /** @inheritDoc */
  get spaceDid(): string {
    return this.#spaceDid;
  }

  /** Floor sequence before which historical entries have been compacted. */
  get historyFloorSeq(): SeqNo {
    return this.#historyFloorSeq;
  }

  /** Tier-2 `SlottedPageArena` instrumentation and page container. */
  get slottedArena(): SlottedPageArena {
    return this.#arena;
  }

  /** Tier-3 `TimingNormalizedCas` container. */
  get cas(): TimingNormalizedCas {
    return this.#cas;
  }

  /**
   * Internal Tier-2 arena stats, checkpoint path, and WAL offset exposed for
   * unit tests.
   */
  get accessForTestingOnly(): {
    readonly checkpointPath: string;
    readonly walPath: string;
    readonly walByteOffset: number;
    readonly appliedCheckpointSeq: SeqNo;
    readonly arenaStats: SlottedArenaStats;
  } {
    return {
      checkpointPath: this.#checkpointPath,
      walPath: this.#walPath,
      walByteOffset: this.#walByteOffset,
      appliedCheckpointSeq: this.#appliedCheckpointSeq,
      arenaStats: this.#arena.stats,
    };
  }

  /** @inheritDoc */
  headSeq(): SeqNo {
    return this.#headSeq;
  }

  /** @inheritDoc */
  userHeadSeq(ownerDid: string): UserSeqNo {
    return this.#userSeqHeads.get(ownerDid) ?? 0;
  }

  /** @inheritDoc */
  currentLtHashHex(): string {
    return this.#ltHash.digestHex();
  }

  /** @inheritDoc */
  currentMmrRootHex(): string {
    return this.#mmr.rootHex();
  }

  /** @inheritDoc */
  isParkedCold(): boolean {
    return this.#parkedCold;
  }

  /** Returns all registered relation schemas in ascending `relationId` order. */
  registeredSchemas(): readonly RelationSchema[] {
    return [...this.#schemas.values()].sort(
      (a, b) => a.relationId - b.relationId,
    );
  }

  /** @inheritDoc */
  registerSchema(schema: RelationSchema): void {
    this.#assertActive();
    const existing = this.#schemas.get(schema.relationId);
    if (
      existing !== undefined && existing.descriptorId === schema.descriptorId
    ) {
      return;
    }
    this.#schemas.set(schema.relationId, schema);
    this.#appendGovernanceRecord(schema);
  }

  /**
   * Returns or creates the Tier-4 `CrdtTextSidecar` for `(relationId,
   * primaryKey, slotId)` using uniform `columnConfId`.
   */
  getOrCreateCrdtSidecar(
    relationId: RelationId,
    primaryKey: string,
    slotId: SlotId,
    columnConfId: ConfClassId = 0,
  ): CrdtTextSidecar {
    this.#assertActive();
    const key = `${relationId}\0${slotId}\0${primaryKey}`;
    let sidecar = this.#crdtSidecars.get(key);
    if (sidecar === undefined) {
      sidecar = new CrdtTextSidecar(columnConfId);
      this.#crdtSidecars.set(key, sidecar);
    }
    return sidecar;
  }

  /** @inheritDoc */
  commitWave(
    wave: CommitWaveInput,
    counters?: WorkCounters,
  ): CommitWaveResult {
    return this.commitGroup([wave], counters)[0];
  }

  /** @inheritDoc */
  commitGroup(
    waves: readonly CommitWaveInput[],
    counters?: WorkCounters,
  ): readonly CommitWaveResult[] {
    this.#assertActive();
    if (waves.length === 0) {
      return [];
    }

    const preparedFrames: Uint8Array[] = [];
    const results: CommitWaveResult[] = [];
    let totalWalBytes = 0;

    // Validate outbox / egress transitions across the batch before mutating state.
    let simHeadSeq = this.#headSeq;
    const simUserSeqs = new Map(this.#userSeqHeads);
    const simOutbox = new Map<string, number>();
    for (const [id, intent] of this.#outbox) {
      simOutbox.set(id, intent.stagedAtSeq);
    }
    const simEgress = new Set(this.#egress.keys());
    for (const wave of waves) {
      const assignedSeq = wave.partition.kind === "space"
        ? ++simHeadSeq
        : (simUserSeqs.get(wave.partition.ownerDid) ?? 0) + 1;
      if (wave.partition.kind === "user") {
        simUserSeqs.set(wave.partition.ownerDid, assignedSeq);
      }
      if (wave.egressOutcome !== undefined) {
        const outcome = wave.egressOutcome;
        if (assignedSeq <= outcome.stagedAtSeq) {
          throw new Error(
            `CFC §8.10.7 violation: egress outcome at seq=${assignedSeq} must be > stagedAtSeq=${outcome.stagedAtSeq}`,
          );
        }
        if (simEgress.has(outcome.outboxId)) {
          throw new Error(
            `Duplicate create-only egress record for outboxId=${outcome.outboxId}`,
          );
        }
        const stagedSeq = simOutbox.get(outcome.outboxId);
        if (stagedSeq === undefined || stagedSeq !== outcome.stagedAtSeq) {
          throw new Error(
            `Missing matching staged outbox intent ${outcome.outboxId} at seq=${outcome.stagedAtSeq}`,
          );
        }
        simEgress.add(outcome.outboxId);
        simOutbox.delete(outcome.outboxId);
      }
      for (const intent of wave.stagedOutboxIntents) {
        if (intent.stagedAtSeq !== 0 && intent.stagedAtSeq !== assignedSeq) {
          throw new Error(
            `Outbox intent ${intent.outboxId} stagedAtSeq=${intent.stagedAtSeq} disagrees with committed seq=${assignedSeq}`,
          );
        }
        if (simOutbox.has(intent.outboxId) || simEgress.has(intent.outboxId)) {
          throw new Error(`Duplicate outboxId=${intent.outboxId}`);
        }
        simOutbox.set(intent.outboxId, assignedSeq);
      }
    }

    for (const wave of waves) {
      const assignedSeq = wave.partition.kind === "space"
        ? this.#headSeq + 1
        : (this.#userSeqHeads.get(wave.partition.ownerDid) ?? 0) + 1;

      const walSeq = this.#walSeq + 1;
      const encodedWave = encodeWavePayload(
        wave,
        (relId) => this.#schemas.get(relId),
      );
      const { frameBytes, frameHash } = buildWalFrame(
        wave.partition.kind,
        walSeq,
        assignedSeq,
        this.#lastFrameHash,
        encodedWave,
        this.#enclaveKey,
      );
      preparedFrames.push(frameBytes);
      totalWalBytes += frameBytes.byteLength;

      // Apply in-memory state transitions after validating egress outcome rules.
      this.#applyWaveInMemory(wave, assignedSeq, walSeq, frameHash);

      results.push({
        committedSeq: assignedSeq,
        ltHashHex: this.#ltHash.digestHex(),
        mmrRootHex: this.#mmr.rootHex(),
      });
    }

    const batchBuf = new Uint8Array(totalWalBytes);
    let offset = 0;
    for (const frame of preparedFrames) {
      batchBuf.set(frame, offset);
      offset += frame.byteLength;
    }

    let written = 0;
    while (written < batchBuf.length) {
      written += this.#walFile!.writeSync(batchBuf.subarray(written));
    }
    this.#walFile!.syncDataSync();
    this.#walByteOffset += batchBuf.byteLength;

    if (counters !== undefined) {
      counters.walRecordsWritten += waves.length;
      counters.walBytesWritten += batchBuf.byteLength;
    }
    return results;
  }

  /** @inheritDoc */
  getTuple(
    relationId: RelationId,
    primaryKey: string,
    options?: {
      readonly userPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): StoredTuple | undefined {
    this.#assertActive();
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
    }
    if (options?.userPartitionDid !== undefined) {
      const bytes = this.#userCur
        .get(options.userPartitionDid)
        ?.get(relationId)
        ?.get(primaryKey);
      if (bytes === undefined) return undefined;
      if (options.counters !== undefined) {
        options.counters.rowsVisited += 1;
      }
      return decodeBinaryTuple(bytes);
    }

    const slot = this.#cur.get(relationId)?.get(primaryKey);
    if (slot === undefined) return undefined;
    if (options?.counters !== undefined) {
      options.counters.rowsVisited += 1;
    }
    return decodeBinaryTuple(this.#readMaterializedBytes(slot));
  }

  /** @inheritDoc */
  scanRelation(
    relationId: RelationId,
    options?: {
      readonly afterPrimaryKey?: string;
      readonly limit?: number;
      readonly includeUserPartitionDid?: string;
      readonly counters?: WorkCounters;
    },
  ): readonly StoredTuple[] {
    this.#assertActive();
    const afterKey = options?.afterPrimaryKey;
    const limit = options?.limit;
    const merged = new Map<string, Uint8Array>();

    const relMap = this.#cur.get(relationId);
    if (relMap !== undefined) {
      for (const [pk, slot] of relMap) {
        if (afterKey !== undefined && pk <= afterKey) continue;
        merged.set(pk, this.#readMaterializedBytes(slot));
      }
    }

    if (options?.includeUserPartitionDid !== undefined) {
      const userMap = this.#userCur
        .get(options.includeUserPartitionDid)
        ?.get(relationId);
      if (userMap !== undefined) {
        for (const [pk, bytes] of userMap) {
          if (afterKey !== undefined && pk <= afterKey) continue;
          merged.set(pk, bytes);
        }
      }
    }

    const sortedKeys = [...merged.keys()].sort();
    const takeCount = limit !== undefined
      ? Math.min(limit, sortedKeys.length)
      : sortedKeys.length;

    const out: StoredTuple[] = [];
    for (let i = 0; i < takeCount; i++) {
      out.push(decodeBinaryTuple(merged.get(sortedKeys[i])!));
    }
    if (options?.counters !== undefined) {
      options.counters.indexSeeks += 1;
      options.counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  probeByTargetCap(
    relationId: RelationId,
    targetHandleId: string,
    counters?: WorkCounters,
  ): readonly StoredTuple[] {
    this.#assertActive();
    const pks = this.#refin.get(relationId)?.get(targetHandleId);
    if (pks === undefined || pks.size === 0) {
      if (counters !== undefined) {
        counters.indexSeeks += 1;
      }
      return [];
    }
    const sortedPks = [...pks].sort();
    const relMap = this.#cur.get(relationId);
    const out: StoredTuple[] = [];
    for (const pk of sortedPks) {
      const slot = relMap?.get(pk);
      if (slot !== undefined) {
        out.push(decodeBinaryTuple(this.#readMaterializedBytes(slot)));
      }
    }
    if (counters !== undefined) {
      counters.indexSeeks += 1;
      counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  readAspectDeltasSince(
    relationId: RelationId,
    sinceSeq: SeqNo,
    counters?: WorkCounters,
  ): readonly ZSetDelta[] {
    this.#assertActive();
    const list = this.#aspectPostings.get(relationId);
    if (counters !== undefined) {
      counters.indexSeeks += 1;
    }
    if (list === undefined || list.length === 0) {
      return [];
    }
    const startIdx = lowerBoundPostings(list, sinceSeq + 1);
    const out: ZSetDelta[] = [];
    for (let i = startIdx; i < list.length; i++) {
      const entry = list[i];
      out.push({
        relationId,
        tuple: decodeBinaryTuple(entry.encodedBytes),
        weight: entry.weight,
      });
    }
    if (counters !== undefined) {
      counters.rowsVisited += out.length;
    }
    return out;
  }

  /** @inheritDoc */
  pendingOutboxIntents(): readonly StagedOutboxIntent[] {
    this.#assertActive();
    return [...this.#outbox.values()].sort(
      (a, b) => a.stagedAtSeq - b.stagedAtSeq,
    );
  }

  /** @inheritDoc */
  egressOutcomes(): readonly EgressOutcomeRecord[] {
    this.#assertActive();
    return [...this.#egress.values()].sort(
      (a, b) => a.recordedAtSeq - b.recordedAtSeq,
    );
  }

  /** @inheritDoc */
  saveMatCheckpoint(
    key: string,
    planHash: ContentDigest,
    atSeq: SeqNo,
    payload: Uint8Array,
  ): void {
    this.#assertActive();
    this.#mat.set(`${key}\0${planHash}`, {
      atSeq,
      payload: payload.slice(),
    });
  }

  /** @inheritDoc */
  loadMatCheckpoint(
    key: string,
    expectedPlanHash: ContentDigest,
  ): { readonly atSeq: SeqNo; readonly payload: Uint8Array } | undefined {
    this.#assertActive();
    const hit = this.#mat.get(`${key}\0${expectedPlanHash}`);
    if (hit === undefined) return undefined;
    return { atSeq: hit.atSeq, payload: hit.payload.slice() };
  }

  /**
   * Returns the pre-image of `(relationId, primaryKey)` immediately prior to
   * `seq` (`null` if `seq` created the row, `undefined` if untouched at `seq`).
   */
  readPreImageAtSeq(
    relationId: RelationId,
    primaryKey: string,
    seq: SeqNo,
  ): StoredTuple | null | undefined {
    this.#assertActive();
    const entries = this.#hist.get(`${relationId}\0${primaryKey}`);
    if (entries === undefined) return undefined;
    const hit = entries.find((e) => e.replacedAtSeq === seq);
    if (hit === undefined) return undefined;
    return hit.wasAbsent ? null : decodeBinaryTuple(hit.encodedBytes);
  }

  /** Reconstructs the shared-partition snapshot as of `targetSeq`. */
  readSnapshotAtSeq(targetSeq: SeqNo): readonly StoredTuple[] {
    this.#assertActive();
    if (targetSeq < 0 || targetSeq > this.#headSeq) {
      throw new RangeError(
        `targetSeq ${targetSeq} out of bounds [0, ${this.#headSeq}]`,
      );
    }
    const tuples: StoredTuple[] = [];
    const dirtyKeys = new Map<
      string,
      { relationId: RelationId; primaryKey: string; entry: HistoryVersionEntry }
    >();

    for (const [histKey, entries] of this.#hist) {
      const sep = histKey.indexOf("\0");
      const relationId = Number(histKey.slice(0, sep));
      const primaryKey = histKey.slice(sep + 1);
      for (const entry of entries) {
        if (entry.replacedAtSeq > targetSeq) {
          const existing = dirtyKeys.get(histKey);
          if (
            existing === undefined ||
            entry.replacedAtSeq < existing.entry.replacedAtSeq
          ) {
            dirtyKeys.set(histKey, { relationId, primaryKey, entry });
          }
        }
      }
    }

    for (const [relId, relMap] of this.#cur) {
      for (const [pk, slot] of relMap) {
        const histKey = `${relId}\0${pk}`;
        if (!dirtyKeys.has(histKey)) {
          tuples.push(decodeBinaryTuple(this.#readMaterializedBytes(slot)));
        }
      }
    }

    for (const { entry } of dirtyKeys.values()) {
      if (!entry.wasAbsent) {
        tuples.push(decodeBinaryTuple(entry.encodedBytes));
      }
    }

    tuples.sort((a, b) =>
      a.relationId !== b.relationId
        ? a.relationId - b.relationId
        : a.primaryKey < b.primaryKey
        ? -1
        : a.primaryKey > b.primaryKey
        ? 1
        : 0
    );
    return tuples;
  }

  /**
   * Flushes all 4-tier materialized pages, `appliedSeq`, roots, and aspect
   * postings to `checkpoint.bin` (encrypted & MAC-chained when `enclaveKey` is
   * set), so `wakeFromCold()` replays only WAL frames `> appliedSeq`.
   */
  flushCheckpoint(): void {
    this.#assertActive();
    this.#checkpointGeneration += 1;

    const payloadWriter = new ByteWriter(4096);
    payloadWriter.writeU64(this.#headSeq);
    payloadWriter.writeU64(this.#walSeq);
    payloadWriter.writeU64(this.#historyFloorSeq);
    payloadWriter.writeRaw(this.#ltHash.exportBytes());
    payloadWriter.writeU32(this.#mmr.leafCount);
    payloadWriter.writeBytes(this.#mmr.exportPeaks());
    payloadWriter.writeRaw(this.#lastFrameHash);
    payloadWriter.writeU64(this.#walByteOffset);

    // User sequence heads.
    payloadWriter.writeU32(this.#userSeqHeads.size);
    for (const [ownerDid, userSeq] of this.#userSeqHeads) {
      payloadWriter.writeStr(ownerDid);
      payloadWriter.writeU64(userSeq);
    }

    // Tier-2 SlottedPageArena pages.
    const arenaPages = this.#arena.exportPages();
    payloadWriter.writeU32(arenaPages.length);
    for (const page of arenaPages) {
      payloadWriter.writeU32(page.pageId);
      payloadWriter.writeU32(page.generation);
      payloadWriter.writeBytes(page.bytes);
    }

    // Tier-3 CAS RAM bindings.
    const casBindings = this.#cas.exportBindings();
    payloadWriter.writeU32(casBindings.length);
    for (const b of casBindings) {
      payloadWriter.writeStr(b.digest);
      payloadWriter.writeU32(b.confId);
      payloadWriter.writeU32(b.declaredConfId);
      payloadWriter.writeU32(b.byteLength);
      payloadWriter.writeU32(b.refCount);
    }

    // Shared `cur` slot map across Tiers 1/2/3.
    let totalCurRows = 0;
    for (const relMap of this.#cur.values()) {
      totalCurRows += relMap.size;
    }
    payloadWriter.writeU32(totalCurRows);
    for (const [relId, relMap] of this.#cur) {
      for (const [pk, slot] of relMap) {
        payloadWriter.writeU32(relId);
        payloadWriter.writeStr(pk);
        payloadWriter.writeU64(slot.createdSeq);
        payloadWriter.writeU64(slot.updatedSeq);
        payloadWriter.writeU32(slot.opIdx);
        payloadWriter.writeU8(slot.tier);
        if (slot.tier === 1) {
          payloadWriter.writeBytes(slot.bytes);
        } else if (slot.tier === 2) {
          payloadWriter.writeU32(slot.handle.pageId);
          payloadWriter.writeU32(slot.handle.slotIdx);
          payloadWriter.writeU32(slot.handle.byteLength);
        } else {
          payloadWriter.writeStr(slot.digest);
        }
      }
    }

    // Isolated `user_cur` rows.
    let totalUserRows = 0;
    for (const relMap of this.#userCur.values()) {
      for (const rows of relMap.values()) {
        totalUserRows += rows.size;
      }
    }
    payloadWriter.writeU32(totalUserRows);
    for (const [ownerDid, relMap] of this.#userCur) {
      for (const [relId, rows] of relMap) {
        for (const [pk, bytes] of rows) {
          payloadWriter.writeStr(ownerDid);
          payloadWriter.writeU32(relId);
          payloadWriter.writeStr(pk);
          payloadWriter.writeBytes(bytes);
        }
      }
    }

    // Aspect postings.
    payloadWriter.writeU32(this.#aspectPostings.size);
    for (const [relId, entries] of this.#aspectPostings) {
      payloadWriter.writeU32(relId);
      payloadWriter.writeU32(entries.length);
      for (const e of entries) {
        payloadWriter.writeU64(e.seq);
        payloadWriter.writeU32(e.opIdx);
        payloadWriter.writeU8(e.weight === 1 ? 1 : 2);
        payloadWriter.writeBytes(e.encodedBytes);
      }
    }

    // History pre-images.
    payloadWriter.writeU32(this.#hist.size);
    for (const [histKey, entries] of this.#hist) {
      payloadWriter.writeStr(histKey);
      payloadWriter.writeU32(entries.length);
      for (const e of entries) {
        payloadWriter.writeU64(e.replacedAtSeq);
        payloadWriter.writeU8(e.wasAbsent ? 1 : 0);
        payloadWriter.writeBytes(e.encodedBytes);
      }
    }

    // Outbox + Egress.
    payloadWriter.writeU32(this.#outbox.size);
    for (const intent of this.#outbox.values()) {
      payloadWriter.writeStr(intent.outboxId);
      payloadWriter.writeU64(intent.stagedAtSeq);
      payloadWriter.writeStr(intent.sinkName);
      payloadWriter.writeStr(intent.destination);
      payloadWriter.writeStr(intent.valueDigest);
      payloadWriter.writeStr(intent.payloadText);
      payloadWriter.writeStr(intent.idempotencyKey);
      payloadWriter.writeU32(intent.payloadConfId);
      payloadWriter.writeU32(intent.payloadIntegId);
      payloadWriter.writeStr(intent.consumedGrantId ?? "");
    }
    payloadWriter.writeU32(this.#egress.size);
    for (const rec of this.#egress.values()) {
      payloadWriter.writeStr(rec.outboxId);
      payloadWriter.writeU64(rec.stagedAtSeq);
      payloadWriter.writeU64(rec.recordedAtSeq);
      payloadWriter.writeStr(rec.status);
      payloadWriter.writeStr(rec.destination);
      payloadWriter.writeStr(rec.valueDigest);
    }

    const plainPayload = payloadWriter.toUint8Array();
    const out = this.#sealCheckpointEnvelope(plainPayload);

    const tmpPath = `${this.#checkpointPath}.tmp`;
    const file = Deno.openSync(tmpPath, {
      write: true,
      create: true,
      truncate: true,
    });
    try {
      let written = 0;
      while (written < out.length) {
        written += file.writeSync(out.subarray(written));
      }
      file.syncDataSync();
    } finally {
      file.close();
    }
    Deno.renameSync(tmpPath, this.#checkpointPath);
    this.#appliedCheckpointSeq = this.#walSeq;
    this.#writeCheckpointMetaMarker();
  }

  /**
   * Advances `historyFloorSeq` and prunes pre-images older than `floorSeq`.
   */
  compactHistoryBefore(floorSeq: SeqNo): void {
    this.#assertActive();
    if (floorSeq < this.#historyFloorSeq) {
      throw new RangeError(
        `Cannot regress historyFloorSeq from ${this.#historyFloorSeq} to ${floorSeq}`,
      );
    }
    this.#historyFloorSeq = floorSeq;
    for (const [key, list] of this.#hist) {
      const kept = list.filter((e) => e.replacedAtSeq >= floorSeq);
      if (kept.length === 0) {
        this.#hist.delete(key);
      } else {
        this.#hist.set(key, kept);
      }
    }
  }

  /** @inheritDoc */
  parkCold(): void {
    if (this.#closed || this.#parkedCold) return;
    this.flushCheckpoint();
    this.#walFile?.close();
    this.#walFile = undefined;
    this.#schemas.clear();
    this.#userSeqHeads.clear();
    this.#cur.clear();
    this.#userCur.clear();
    this.#refin.clear();
    this.#rowCapCache.clear();
    this.#aspectPostings.clear();
    this.#hist.clear();
    this.#outbox.clear();
    this.#egress.clear();
    this.#crdtSidecars.clear();
    this.#arena.clear();
    this.#cas.clearMemory();
    this.#parkedCold = true;
  }

  /** @inheritDoc */
  wakeFromCold(): void {
    if (this.#closed) {
      throw new Error("Cannot wake permanently closed MmrSlottedTupleStore");
    }
    if (!this.#parkedCold) return;
    this.#openAndRecover();
    this.#parkedCold = false;
  }

  /** @inheritDoc */
  close(): void {
    if (this.#closed) return;
    if (!this.#parkedCold) {
      this.#walFile?.close();
      this.#walFile = undefined;
    }
    this.#closed = true;
    this.#parkedCold = false;
  }

  #assertActive(): void {
    if (this.#closed) {
      throw new Error("MmrSlottedTupleStore is closed");
    }
    if (this.#parkedCold) {
      throw new Error(
        "MmrSlottedTupleStore is parked COLD; call wakeFromCold() first",
      );
    }
  }

  #openAndRecover(): void {
    this.#headSeq = 0;
    this.#appliedCheckpointSeq = 0;
    this.#appliedCheckpointWalOffset = 0;
    this.#historyFloorSeq = 0;
    this.#walSeq = 0;
    this.#walByteOffset = 0;
    this.#lastFrameHash = new Uint8Array(32);
    this.#ltHash.reset();
    this.#mmr.loadState(0, new Uint8Array(0));
    this.#schemas.clear();
    this.#userSeqHeads.clear();
    this.#cur.clear();
    this.#userCur.clear();
    this.#refin.clear();
    this.#rowCapCache.clear();
    this.#aspectPostings.clear();
    this.#hist.clear();
    this.#outbox.clear();
    this.#egress.clear();
    this.#arena.clear();
    this.#cas.clearMemory();

    this.#loadGovernanceLog();
    this.#loadCheckpointIfPresent();
    this.#replayWalTail();

    this.#walFile = Deno.openSync(this.#walPath, {
      read: true,
      write: true,
      create: true,
      append: true,
    });
    const stat = this.#walFile.statSync();
    this.#walByteOffset = stat.size;
  }

  #appendGovernanceRecord(schema: RelationSchema): void {
    const jsonBytes = TEXT_ENCODER.encode(JSON.stringify(schema));
    const w = new ByteWriter(12 + jsonBytes.length);
    w.writeU8(GOV_MAGIC[0]);
    w.writeU8(GOV_MAGIC[1]);
    w.writeU8(GOV_MAGIC[2]);
    w.writeU8(GOV_MAGIC[3]);
    w.writeBytes(jsonBytes);
    const frame = w.toUint8Array();
    const f = Deno.openSync(this.#govPath, {
      write: true,
      create: true,
      append: true,
    });
    try {
      let written = 0;
      while (written < frame.length) {
        written += f.writeSync(frame.subarray(written));
      }
      f.syncDataSync();
    } finally {
      f.close();
    }
  }

  #loadGovernanceLog(): void {
    let bytes: Uint8Array;
    try {
      bytes = Deno.readFileSync(this.#govPath);
    } catch (err) {
      if (err instanceof Deno.errors.NotFound) return;
      throw err;
    }
    const r = new ByteReader(bytes);
    while (r.position < bytes.length) {
      const m0 = r.readU8();
      const m1 = r.readU8();
      const m2 = r.readU8();
      const m3 = r.readU8();
      if (
        m0 !== GOV_MAGIC[0] ||
        m1 !== GOV_MAGIC[1] ||
        m2 !== GOV_MAGIC[2] ||
        m3 !== GOV_MAGIC[3]
      ) {
        throw new Error("Corrupted governance sub-log header");
      }
      const schemaJson = TEXT_DECODER.decode(r.readBytes());
      const schema = JSON.parse(schemaJson) as RelationSchema;
      this.#schemas.set(schema.relationId, schema);
    }
  }

  #sealCheckpointEnvelope(plainPayload: Uint8Array): Uint8Array {
    if (this.#enclaveKey === undefined) {
      const w = new ByteWriter(16 + plainPayload.length);
      w.writeU8(CHECKPOINT_MAGIC[0]);
      w.writeU8(CHECKPOINT_MAGIC[1]);
      w.writeU8(CHECKPOINT_MAGIC[2]);
      w.writeU8(CHECKPOINT_MAGIC[3]);
      w.writeU32(this.#checkpointGeneration);
      w.writeU64(this.#walSeq);
      w.writeBytes(plainPayload);
      return w.toUint8Array();
    }

    const pageId = 1;
    const prevMac = this.#lastCheckpointTailMac;
    const ciphertext = enclaveEncryptPage(
      this.#enclaveKey,
      this.#spaceDid,
      pageId,
      this.#checkpointGeneration,
      prevMac,
      plainPayload,
    );
    const mac = enclaveMacPage(
      this.#enclaveKey,
      this.#spaceDid,
      pageId,
      this.#checkpointGeneration,
      prevMac,
      ciphertext,
    );
    this.#lastCheckpointTailMac = mac;

    const w = new ByteWriter(80 + ciphertext.length);
    w.writeU8(ENCLAVE_PAGE_MAGIC[0]);
    w.writeU8(ENCLAVE_PAGE_MAGIC[1]);
    w.writeU8(ENCLAVE_PAGE_MAGIC[2]);
    w.writeU8(ENCLAVE_PAGE_MAGIC[3]);
    w.writeU32(pageId);
    w.writeU32(this.#checkpointGeneration);
    w.writeRaw(prevMac);
    w.writeBytes(ciphertext);
    w.writeRaw(mac);
    return w.toUint8Array();
  }

  #openCheckpointEnvelope(fileBytes: Uint8Array): Uint8Array {
    if (fileBytes.length < 12) {
      throw new EnclavePageAuthenticationError("Truncated checkpoint header");
    }
    const isEnclave = fileBytes[0] === ENCLAVE_PAGE_MAGIC[0] &&
      fileBytes[1] === ENCLAVE_PAGE_MAGIC[1] &&
      fileBytes[2] === ENCLAVE_PAGE_MAGIC[2] &&
      fileBytes[3] === ENCLAVE_PAGE_MAGIC[3];

    if (this.#enclaveKey !== undefined) {
      if (!isEnclave) {
        throw new EnclavePageAuthenticationError(
          "Expected enclave AEAD page envelope, found unencrypted checkpoint",
        );
      }
      const r = new ByteReader(fileBytes, 4);
      const pageId = r.readU32();
      const generation = r.readU32();
      const prevMac = readFixed32(r);
      const ciphertext = r.readBytes();
      const mac = readFixed32(r);

      const expectedMeta = this.#readCheckpointMetaMarker();
      if (
        expectedMeta !== undefined &&
        (generation < expectedMeta.generation ||
          !constantTimeEqual(mac, expectedMeta.tailMac))
      ) {
        throw new EnclavePageAuthenticationError(
          `Enclave page rollback detected: generation=${generation}, expected=${expectedMeta.generation}`,
        );
      }

      const computedMac = enclaveMacPage(
        this.#enclaveKey,
        this.#spaceDid,
        pageId,
        generation,
        prevMac,
        ciphertext,
      );
      if (!constantTimeEqual(mac, computedMac)) {
        throw new EnclavePageAuthenticationError(
          `Enclave page MAC verification failed for pageId=${pageId} generation=${generation}`,
        );
      }
      this.#checkpointGeneration = generation;
      this.#lastCheckpointTailMac = mac;
      return enclaveDecryptPage(
        this.#enclaveKey,
        this.#spaceDid,
        pageId,
        generation,
        prevMac,
        ciphertext,
      );
    }

    if (
      fileBytes[0] !== CHECKPOINT_MAGIC[0] ||
      fileBytes[1] !== CHECKPOINT_MAGIC[1] ||
      fileBytes[2] !== CHECKPOINT_MAGIC[2] ||
      fileBytes[3] !== CHECKPOINT_MAGIC[3]
    ) {
      throw new Error("Invalid checkpoint magic header");
    }
    const r = new ByteReader(fileBytes, 4);
    this.#checkpointGeneration = r.readU32();
    this.#appliedCheckpointSeq = Number(r.readU64());
    return r.readBytes();
  }

  #writeCheckpointMetaMarker(): void {
    if (this.#enclaveKey === undefined) return;
    const metaPath = join(this.#storeDir, "enclave-meta.bin");
    const w = new ByteWriter(40);
    w.writeU32(this.#checkpointGeneration);
    w.writeRaw(this.#lastCheckpointTailMac);
    Deno.writeFileSync(metaPath, w.toUint8Array());
  }

  #readCheckpointMetaMarker():
    | { readonly generation: number; readonly tailMac: Uint8Array }
    | undefined {
    const metaPath = join(this.#storeDir, "enclave-meta.bin");
    let bytes: Uint8Array;
    try {
      bytes = Deno.readFileSync(metaPath);
    } catch (err) {
      if (err instanceof Deno.errors.NotFound) return undefined;
      throw err;
    }
    const r = new ByteReader(bytes);
    const generation = r.readU32();
    const tailMac = readFixed32(r);
    return { generation, tailMac };
  }

  #loadCheckpointIfPresent(): void {
    let fileBytes: Uint8Array;
    try {
      fileBytes = Deno.readFileSync(this.#checkpointPath);
    } catch (err) {
      if (err instanceof Deno.errors.NotFound) return;
      throw err;
    }

    const plainPayload = this.#openCheckpointEnvelope(fileBytes);
    const r = new ByteReader(plainPayload);
    this.#headSeq = Number(r.readU64());
    this.#walSeq = Number(r.readU64());
    this.#appliedCheckpointSeq = this.#walSeq;
    this.#historyFloorSeq = Number(r.readU64());
    const ltHashBytes = new Uint8Array(LTHASH_BYTES);
    for (let i = 0; i < LTHASH_BYTES; i++) {
      ltHashBytes[i] = r.readU8();
    }
    this.#ltHash.loadBytes(ltHashBytes);
    const mmrLeaves = r.readU32();
    const mmrPeaks = r.readBytes();
    this.#mmr.loadState(mmrLeaves, mmrPeaks);
    this.#lastFrameHash = readFixed32(r);
    this.#appliedCheckpointWalOffset = Number(r.readU64());

    const userCount = r.readU32();
    for (let i = 0; i < userCount; i++) {
      const ownerDid = r.readStr();
      const userSeq = Number(r.readU64());
      this.#userSeqHeads.set(ownerDid, userSeq);
    }

    const arenaPageCount = r.readU32();
    const pages: {
      pageId: number;
      generation: number;
      bytes: Uint8Array;
    }[] = [];
    for (let i = 0; i < arenaPageCount; i++) {
      const pageId = r.readU32();
      const generation = r.readU32();
      const bytes = r.readBytes();
      pages.push({ pageId, generation, bytes });
    }
    this.#arena.loadPages(pages);

    const casCount = r.readU32();
    const bindings: CasLabelBinding[] = [];
    for (let i = 0; i < casCount; i++) {
      bindings.push({
        digest: r.readStr(),
        confId: r.readU32(),
        declaredConfId: r.readU32(),
        byteLength: r.readU32(),
        refCount: r.readU32(),
      });
    }
    this.#cas.loadBindings(bindings);

    const curCount = r.readU32();
    for (let i = 0; i < curCount; i++) {
      const relId = r.readU32();
      const pk = r.readStr();
      const createdSeq = Number(r.readU64());
      const updatedSeq = Number(r.readU64());
      const opIdx = r.readU32();
      const tier = r.readU8();
      let relMap = this.#cur.get(relId);
      if (relMap === undefined) {
        relMap = new Map();
        this.#cur.set(relId, relMap);
      }
      let slot: MaterializedSlot;
      if (tier === 1) {
        slot = {
          tier: 1,
          bytes: r.readBytes(),
          createdSeq,
          updatedSeq,
          opIdx,
        };
      } else if (tier === 2) {
        const pageId = r.readU32();
        const slotIdx = r.readU32();
        const byteLength = r.readU32();
        slot = {
          tier: 2,
          handle: { pageId, slotIdx, byteLength },
          createdSeq,
          updatedSeq,
          opIdx,
        };
      } else {
        slot = {
          tier: 3,
          digest: r.readStr(),
          createdSeq,
          updatedSeq,
          opIdx,
        };
      }
      relMap.set(pk, slot);
      const tuple = decodeBinaryTuple(this.#readMaterializedBytes(slot));
      this.#indexTupleCaps(relId, pk, tuple);
    }

    const userRowCount = r.readU32();
    for (let i = 0; i < userRowCount; i++) {
      const ownerDid = r.readStr();
      const relId = r.readU32();
      const pk = r.readStr();
      const bytes = r.readBytes();
      this.#setUserCur(ownerDid, relId, pk, bytes);
    }

    const aspectRelCount = r.readU32();
    for (let i = 0; i < aspectRelCount; i++) {
      const relId = r.readU32();
      const len = r.readU32();
      const list: AspectPostingEntry[] = [];
      for (let j = 0; j < len; j++) {
        list.push({
          seq: Number(r.readU64()),
          opIdx: r.readU32(),
          weight: r.readU8() === 1 ? 1 : -1,
          encodedBytes: r.readBytes(),
        });
      }
      this.#aspectPostings.set(relId, list);
    }

    const histKeyCount = r.readU32();
    for (let i = 0; i < histKeyCount; i++) {
      const histKey = r.readStr();
      const len = r.readU32();
      const list: HistoryVersionEntry[] = [];
      for (let j = 0; j < len; j++) {
        list.push({
          replacedAtSeq: Number(r.readU64()),
          wasAbsent: r.readU8() === 1,
          encodedBytes: r.readBytes(),
        });
      }
      this.#hist.set(histKey, list);
    }

    const outboxCount = r.readU32();
    for (let i = 0; i < outboxCount; i++) {
      const outboxId = r.readStr();
      const stagedAtSeq = Number(r.readU64());
      const sinkName = r.readStr();
      const destination = r.readStr();
      const valueDigest = r.readStr();
      const payloadText = r.readStr();
      const idempotencyKey = r.readStr();
      const payloadConfId = r.readU32();
      const payloadIntegId = r.readU32();
      const grantRaw = r.readStr();
      this.#outbox.set(outboxId, {
        outboxId,
        stagedAtSeq,
        sinkName,
        destination,
        valueDigest,
        payloadText,
        idempotencyKey,
        payloadConfId,
        payloadIntegId,
        ...(grantRaw.length > 0 ? { consumedGrantId: grantRaw } : {}),
      });
    }

    const egressCount = r.readU32();
    for (let i = 0; i < egressCount; i++) {
      const outboxId = r.readStr();
      const stagedAtSeq = Number(r.readU64());
      const recordedAtSeq = Number(r.readU64());
      const status = r.readStr() as "sent" | "fenced-ambiguous";
      const destination = r.readStr();
      const valueDigest = r.readStr();
      this.#egress.set(outboxId, {
        outboxId,
        stagedAtSeq,
        recordedAtSeq,
        status,
        destination,
        valueDigest,
      });
    }
  }

  #replayWalTail(): void {
    let stat: Deno.FileInfo;
    try {
      stat = Deno.statSync(this.#walPath);
    } catch (err) {
      if (err instanceof Deno.errors.NotFound) return;
      throw err;
    }
    if (stat.size <= this.#appliedCheckpointWalOffset) {
      return;
    }

    const tailLen = stat.size - this.#appliedCheckpointWalOffset;
    const tailBytes = new Uint8Array(tailLen);
    const f = Deno.openSync(this.#walPath, { read: true });
    try {
      f.seekSync(this.#appliedCheckpointWalOffset, Deno.SeekMode.Start);
      let readOffset = 0;
      while (readOffset < tailLen) {
        const n = f.readSync(tailBytes.subarray(readOffset));
        if (n === null) break;
        readOffset += n;
      }
    } finally {
      f.close();
    }

    let offset = 0;
    let truncatedAtOffset: number | undefined;
    let prevHash: Uint8Array = this.#lastFrameHash.slice();
    while (offset < tailBytes.length) {
      const outcome = decodeWalFrame(
        tailBytes,
        offset,
        prevHash,
        this.#enclaveKey,
      );
      if (outcome.kind === "truncated_tail") {
        truncatedAtOffset = offset;
        break;
      }
      const { frame, nextOffset } = outcome;
      prevHash = frame.frameHash;
      offset = nextOffset;
      if (frame.walSeq <= this.#appliedCheckpointSeq) {
        continue;
      }
      this.#applyWaveInMemory(
        frame.wave,
        frame.committedSeq,
        frame.walSeq,
        frame.frameHash,
      );
    }
    if (truncatedAtOffset !== undefined) {
      Deno.truncateSync(
        this.#walPath,
        this.#appliedCheckpointWalOffset + truncatedAtOffset,
      );
    }
  }

  #applyWaveInMemory(
    wave: CommitWaveInput,
    assignedSeq: number,
    walSeq: number,
    frameHash: Uint8Array,
  ): void {
    if (wave.egressOutcome !== undefined) {
      const outcome = wave.egressOutcome;
      if (assignedSeq <= outcome.stagedAtSeq) {
        throw new Error(
          `CFC §8.10.7 violation: egress outcome at seq=${assignedSeq} must be > stagedAtSeq=${outcome.stagedAtSeq}`,
        );
      }
      if (this.#egress.has(outcome.outboxId)) {
        throw new Error(
          `Duplicate create-only egress record for outboxId=${outcome.outboxId}`,
        );
      }
      const staged = this.#outbox.get(outcome.outboxId);
      if (staged === undefined || staged.stagedAtSeq !== outcome.stagedAtSeq) {
        throw new Error(
          `Missing matching staged outbox intent ${outcome.outboxId} at seq=${outcome.stagedAtSeq}`,
        );
      }
      // Write permanent create-only egress BEFORE retiring outbox (§8.10.7).
      this.#egress.set(outcome.outboxId, {
        ...outcome,
        recordedAtSeq: assignedSeq,
      });
      this.#outbox.delete(outcome.outboxId);
    }

    for (const intent of wave.stagedOutboxIntents) {
      if (intent.stagedAtSeq !== 0 && intent.stagedAtSeq !== assignedSeq) {
        throw new Error(
          `Outbox intent ${intent.outboxId} stagedAtSeq=${intent.stagedAtSeq} disagrees with committed seq=${assignedSeq}`,
        );
      }
      if (
        this.#outbox.has(intent.outboxId) || this.#egress.has(intent.outboxId)
      ) {
        throw new Error(`Duplicate outboxId=${intent.outboxId}`);
      }
      this.#outbox.set(intent.outboxId, {
        ...intent,
        stagedAtSeq: assignedSeq,
      });
    }

    if (wave.partition.kind === "space") {
      this.#headSeq = assignedSeq;
      for (let i = 0; i < wave.deltas.length; i++) {
        const delta = wave.deltas[i];
        const relId = delta.tuple.relationId;
        const pk = delta.tuple.primaryKey;
        const encoded = ensureTupleEncoded(
          delta.tuple,
          this.#schemas.get(relId),
        );
        const existingSlot = this.#cur.get(relId)?.get(pk);
        const prevBytes = existingSlot !== undefined
          ? this.#readMaterializedBytes(existingSlot)
          : undefined;

        this.#recordHistPreImage(relId, pk, assignedSeq, prevBytes);

        if (delta.weight === 1) {
          if (prevBytes !== undefined) {
            this.#ltHash.removeElement(
              encodeLtHashElement("space", relId, pk, prevBytes),
            );
          }
          this.#ltHash.addElement(
            encodeLtHashElement("space", relId, pk, encoded),
          );
          this.#writeMaterializedTuple(
            relId,
            pk,
            delta.tuple,
            encoded,
            existingSlot,
          );
          this.#indexTupleCaps(relId, pk, delta.tuple);
        } else {
          if (prevBytes !== undefined) {
            this.#ltHash.removeElement(
              encodeLtHashElement("space", relId, pk, prevBytes),
            );
            this.#deleteMaterializedTuple(relId, pk, existingSlot!);
            this.#removeTupleCaps(relId, pk);
          }
        }

        let postings = this.#aspectPostings.get(relId);
        if (postings === undefined) {
          postings = [];
          this.#aspectPostings.set(relId, postings);
        }
        postings.push({
          seq: assignedSeq,
          opIdx: i,
          weight: delta.weight,
          encodedBytes: encoded,
        });
      }
    } else {
      const ownerDid = wave.partition.ownerDid;
      const partitionTag = `user:${ownerDid}`;
      this.#userSeqHeads.set(ownerDid, assignedSeq);
      for (const delta of wave.deltas) {
        const relId = delta.tuple.relationId;
        const pk = delta.tuple.primaryKey;
        const encoded = ensureTupleEncoded(
          delta.tuple,
          this.#schemas.get(relId),
        );
        const prevBytes = this.#userCur.get(ownerDid)?.get(relId)?.get(pk);
        if (delta.weight === 1) {
          if (prevBytes !== undefined) {
            this.#ltHash.removeElement(
              encodeLtHashElement(partitionTag, relId, pk, prevBytes),
            );
          }
          this.#ltHash.addElement(
            encodeLtHashElement(partitionTag, relId, pk, encoded),
          );
          this.#setUserCur(ownerDid, relId, pk, encoded);
        } else if (prevBytes !== undefined) {
          this.#ltHash.removeElement(
            encodeLtHashElement(partitionTag, relId, pk, prevBytes),
          );
          this.#userCur.get(ownerDid)?.get(relId)?.delete(pk);
        }
      }
    }

    const mmrLeaf = encodeWaveMmrLeaf(
      this.#spaceDid,
      assignedSeq,
      wave,
      (relId) => this.#schemas.get(relId),
    );
    this.#mmr.appendLeaf(mmrLeaf);
    this.#walSeq = walSeq;
    this.#lastFrameHash = frameHash;
  }

  #readMaterializedBytes(slot: MaterializedSlot): Uint8Array {
    if (slot.tier === 1) {
      return slot.bytes;
    }
    if (slot.tier === 2) {
      return this.#arena.get(slot.handle);
    }
    return this.#cas.readBlobInternal(slot.digest);
  }

  #writeMaterializedTuple(
    relId: RelationId,
    pk: string,
    tuple: StoredTuple,
    encoded: Uint8Array,
    existing: MaterializedSlot | undefined,
  ): void {
    let relMap = this.#cur.get(relId);
    if (relMap === undefined) {
      relMap = new Map();
      this.#cur.set(relId, relMap);
    }
    let nextSlot: MaterializedSlot;
    if (encoded.length <= TIER1_MAX_BYTES) {
      if (existing?.tier === 2) {
        this.#arena.delete(existing.handle);
      }
      nextSlot = {
        tier: 1,
        bytes: encoded.slice(),
        createdSeq: tuple.createdSeq,
        updatedSeq: tuple.updatedSeq,
        opIdx: tuple.opIdx,
      };
    } else if (encoded.length <= TIER2_MAX_BYTES) {
      const prevHandle = existing?.tier === 2 ? existing.handle : undefined;
      const handle = this.#arena.put(prevHandle, encoded);
      nextSlot = {
        tier: 2,
        handle,
        createdSeq: tuple.createdSeq,
        updatedSeq: tuple.updatedSeq,
        opIdx: tuple.opIdx,
      };
    } else {
      if (existing?.tier === 2) {
        this.#arena.delete(existing.handle);
      }
      const digest = this.#cas.stageAndCommitBlob(
        encoded,
        tuple.header.derivedConfId,
        tuple.header.declaredConfId,
      );
      nextSlot = {
        tier: 3,
        digest,
        createdSeq: tuple.createdSeq,
        updatedSeq: tuple.updatedSeq,
        opIdx: tuple.opIdx,
      };
    }
    relMap.set(pk, nextSlot);
  }

  #deleteMaterializedTuple(
    relId: RelationId,
    pk: string,
    existing: MaterializedSlot,
  ): void {
    if (existing.tier === 2) {
      this.#arena.delete(existing.handle);
    }
    this.#cur.get(relId)?.delete(pk);
  }

  #setUserCur(
    ownerDid: string,
    relId: RelationId,
    pk: string,
    encoded: Uint8Array,
  ): void {
    let byRel = this.#userCur.get(ownerDid);
    if (byRel === undefined) {
      byRel = new Map();
      this.#userCur.set(ownerDid, byRel);
    }
    let rows = byRel.get(relId);
    if (rows === undefined) {
      rows = new Map();
      byRel.set(relId, rows);
    }
    rows.set(pk, encoded);
  }

  #recordHistPreImage(
    relId: RelationId,
    pk: string,
    seq: SeqNo,
    prevBytes: Uint8Array | undefined,
  ): void {
    const key = `${relId}\0${pk}`;
    let list = this.#hist.get(key);
    if (list === undefined) {
      list = [];
      this.#hist.set(key, list);
    }
    if (list.some((e) => e.replacedAtSeq === seq)) {
      return;
    }
    list.push({
      replacedAtSeq: seq,
      wasAbsent: prevBytes === undefined,
      encodedBytes: prevBytes !== undefined
        ? prevBytes.slice()
        : new Uint8Array(0),
    });
  }

  #indexTupleCaps(relId: RelationId, pk: string, tuple: StoredTuple): void {
    this.#removeTupleCaps(relId, pk);
    const handles = extractCapHandleIds(tuple);
    if (handles.length === 0) return;
    let byHandle = this.#refin.get(relId);
    if (byHandle === undefined) {
      byHandle = new Map();
      this.#refin.set(relId, byHandle);
    }
    for (const h of handles) {
      let set = byHandle.get(h);
      if (set === undefined) {
        set = new Set();
        byHandle.set(h, set);
      }
      set.add(pk);
    }
    this.#rowCapCache.set(`${relId}\0${pk}`, handles);
  }

  #removeTupleCaps(relId: RelationId, pk: string): void {
    const cacheKey = `${relId}\0${pk}`;
    const prevHandles = this.#rowCapCache.get(cacheKey);
    if (prevHandles === undefined) return;
    const byHandle = this.#refin.get(relId);
    if (byHandle !== undefined) {
      for (const h of prevHandles) {
        const set = byHandle.get(h);
        if (set !== undefined) {
          set.delete(pk);
          if (set.size === 0) {
            byHandle.delete(h);
          }
        }
      }
    }
    this.#rowCapCache.delete(cacheKey);
  }
}

function readFixed32(r: ByteReader): Uint8Array {
  const out = new Uint8Array(32);
  for (let i = 0; i < 32; i++) {
    out[i] = r.readU8();
  }
  return out;
}

function lowerBoundPostings(
  entries: readonly AspectPostingEntry[],
  minSeq: SeqNo,
): number {
  let lo = 0;
  let hi = entries.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (entries[mid].seq < minSeq) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}

function enclavePageNonce(
  spaceDid: string,
  pageId: number,
  generation: number,
  prevMac: Uint8Array,
): Uint8Array {
  const w = new ByteWriter(64 + spaceDid.length);
  w.writeStr(spaceDid);
  w.writeU32(pageId);
  w.writeU32(generation);
  w.writeRaw(prevMac);
  return w.toUint8Array();
}

function enclaveEncryptPage(
  key: Uint8Array,
  spaceDid: string,
  pageId: number,
  generation: number,
  prevMac: Uint8Array,
  plaintext: Uint8Array,
): Uint8Array {
  if (plaintext.length === 0) return new Uint8Array(0);
  const nonce = enclavePageNonce(spaceDid, pageId, generation, prevMac);
  const keystream = blake3(nonce, { key, dkLen: plaintext.length });
  const out = new Uint8Array(plaintext.length);
  for (let i = 0; i < plaintext.length; i++) {
    out[i] = plaintext[i] ^ keystream[i];
  }
  return out;
}

function enclaveDecryptPage(
  key: Uint8Array,
  spaceDid: string,
  pageId: number,
  generation: number,
  prevMac: Uint8Array,
  ciphertext: Uint8Array,
): Uint8Array {
  return enclaveEncryptPage(
    key,
    spaceDid,
    pageId,
    generation,
    prevMac,
    ciphertext,
  );
}

function enclaveMacPage(
  key: Uint8Array,
  spaceDid: string,
  pageId: number,
  generation: number,
  prevMac: Uint8Array,
  ciphertext: Uint8Array,
): Uint8Array {
  const w = new ByteWriter(96 + spaceDid.length + ciphertext.length);
  w.writeStr("CFEP-MAC");
  w.writeStr(spaceDid);
  w.writeU32(pageId);
  w.writeU32(generation);
  w.writeRaw(prevMac);
  w.writeBytes(ciphertext);
  return blake3(w.toUint8Array(), { key, dkLen: 32 });
}

function encodeWavePayload(
  wave: CommitWaveInput,
  schemaLookup: (relationId: RelationId) => RelationSchema | undefined,
): Uint8Array {
  const w = new ByteWriter(256);
  w.writeStr(wave.eventId);
  w.writeStr(wave.actorDid);
  w.writeF64(wave.timeSec);
  if (wave.partition.kind === "space") {
    w.writeU8(0);
  } else {
    w.writeU8(1);
    w.writeStr(wave.partition.ownerDid);
  }
  w.writeU32(wave.deltas.length);
  for (const d of wave.deltas) {
    w.writeU8(d.weight === 1 ? 1 : 2);
    w.writeU32(d.tuple.relationId);
    w.writeBytes(
      ensureTupleEncoded(d.tuple, schemaLookup(d.tuple.relationId)),
    );
  }
  w.writeU32(wave.stagedOutboxIntents.length);
  for (const intent of wave.stagedOutboxIntents) {
    w.writeStr(intent.outboxId);
    w.writeU64(intent.stagedAtSeq);
    w.writeStr(intent.sinkName);
    w.writeStr(intent.destination);
    w.writeStr(intent.valueDigest);
    w.writeStr(intent.payloadText);
    w.writeStr(intent.idempotencyKey);
    w.writeU32(intent.payloadConfId);
    w.writeU32(intent.payloadIntegId);
    w.writeStr(intent.consumedGrantId ?? "");
  }
  if (wave.egressOutcome !== undefined) {
    w.writeU8(1);
    w.writeStr(wave.egressOutcome.outboxId);
    w.writeU64(wave.egressOutcome.stagedAtSeq);
    w.writeU64(wave.egressOutcome.recordedAtSeq);
    w.writeStr(wave.egressOutcome.status);
    w.writeStr(wave.egressOutcome.destination);
    w.writeStr(wave.egressOutcome.valueDigest);
  } else {
    w.writeU8(0);
  }
  return w.toUint8Array();
}

function decodeWavePayload(payload: Uint8Array): CommitWaveInput {
  const r = new ByteReader(payload);
  const eventId = r.readStr();
  const actorDid = r.readStr();
  const timeSec = r.readF64();
  const partKind = r.readU8();
  const partition: CommitWaveInput["partition"] = partKind === 0
    ? { kind: "space" }
    : { kind: "user", ownerDid: r.readStr() };

  const deltaCount = r.readU32();
  const deltas: ZSetDelta[] = [];
  for (let i = 0; i < deltaCount; i++) {
    const weight = r.readU8() === 1 ? 1 : -1;
    const relationId = r.readU32();
    const tuple = decodeBinaryTuple(r.readBytes());
    deltas.push({ relationId, tuple, weight });
  }

  const outboxCount = r.readU32();
  const stagedOutboxIntents: StagedOutboxIntent[] = [];
  for (let i = 0; i < outboxCount; i++) {
    const outboxId = r.readStr();
    const stagedAtSeq = Number(r.readU64());
    const sinkName = r.readStr();
    const destination = r.readStr();
    const valueDigest = r.readStr();
    const payloadText = r.readStr();
    const idempotencyKey = r.readStr();
    const payloadConfId = r.readU32();
    const payloadIntegId = r.readU32();
    const grantRaw = r.readStr();
    stagedOutboxIntents.push({
      outboxId,
      stagedAtSeq,
      sinkName,
      destination,
      valueDigest,
      payloadText,
      idempotencyKey,
      payloadConfId,
      payloadIntegId,
      ...(grantRaw.length > 0 ? { consumedGrantId: grantRaw } : {}),
    });
  }

  let egressOutcome: EgressOutcomeRecord | undefined;
  if (r.readU8() === 1) {
    const outboxId = r.readStr();
    const stagedAtSeq = Number(r.readU64());
    const recordedAtSeq = Number(r.readU64());
    const status = r.readStr() as "sent" | "fenced-ambiguous";
    const destination = r.readStr();
    const valueDigest = r.readStr();
    egressOutcome = {
      outboxId,
      stagedAtSeq,
      recordedAtSeq,
      status,
      destination,
      valueDigest,
    };
  }

  return {
    eventId,
    actorDid,
    timeSec,
    partition,
    deltas,
    stagedOutboxIntents,
    ...(egressOutcome !== undefined ? { egressOutcome } : {}),
  };
}

function buildWalFrame(
  partitionKind: "space" | "user",
  walSeq: number,
  committedSeq: number,
  prevFrameHash: Uint8Array,
  payload: Uint8Array,
  enclaveKey: Uint8Array | undefined,
): { readonly frameBytes: Uint8Array; readonly frameHash: Uint8Array } {
  const frameBytes = new Uint8Array(WAL_HEADER_BYTES + payload.length);
  const view = new DataView(frameBytes.buffer);
  frameBytes[0] = WAL_MAGIC[0];
  frameBytes[1] = WAL_MAGIC[1];
  frameBytes[2] = WAL_MAGIC[2];
  frameBytes[3] = WAL_MAGIC[3];
  view.setUint32(4, partitionKind === "space" ? 0 : 1, true);
  view.setBigUint64(8, BigInt(walSeq), true);
  view.setBigUint64(16, BigInt(committedSeq), true);
  view.setUint32(24, payload.length, true);
  view.setUint32(28, 1, true);
  frameBytes.set(
    prevFrameHash.length === 32 ? prevFrameHash : ZERO_MAC_32,
    32,
  );
  const payloadHash = blake3(payload, { dkLen: 32 });
  frameBytes.set(payloadHash, 64);
  const headerMac = enclaveKey !== undefined
    ? blake3(frameBytes.subarray(0, 96), { key: enclaveKey, dkLen: 32 })
    : blake3(frameBytes.subarray(0, 96), { dkLen: 32 });
  frameBytes.set(headerMac, 96);
  frameBytes.set(payload, WAL_HEADER_BYTES);
  const frameHash = blake3(frameBytes, { dkLen: 32 });
  return { frameBytes, frameHash };
}

type WalFrameDecodeOutcome =
  | {
    readonly kind: "frame";
    readonly frame: DecodedWalFrame;
    readonly nextOffset: number;
  }
  | { readonly kind: "truncated_tail" };

function decodeWalFrame(
  walBytes: Uint8Array,
  offset: number,
  expectedPrevHash: Uint8Array,
  enclaveKey: Uint8Array | undefined,
): WalFrameDecodeOutcome {
  if (offset + WAL_HEADER_BYTES > walBytes.length) {
    return { kind: "truncated_tail" };
  }
  const header = walBytes.subarray(offset, offset + WAL_HEADER_BYTES);
  if (
    header[0] !== WAL_MAGIC[0] ||
    header[1] !== WAL_MAGIC[1] ||
    header[2] !== WAL_MAGIC[2] ||
    header[3] !== WAL_MAGIC[3]
  ) {
    throw new Error(`Invalid WAL frame magic at offset ${offset}`);
  }
  const view = new DataView(
    header.buffer,
    header.byteOffset,
    header.byteLength,
  );
  const partCode = view.getUint32(4, true);
  const walSeq = Number(view.getBigUint64(8, true));
  const committedSeq = Number(view.getBigUint64(16, true));
  const payloadLen = view.getUint32(24, true);
  const prevHash = header.subarray(32, 64);
  if (!constantTimeEqual(prevHash, expectedPrevHash)) {
    throw new Error(`WAL prevFrameHash chain break at walSeq=${walSeq}`);
  }
  const expectedHeaderMac = enclaveKey !== undefined
    ? blake3(header.subarray(0, 96), { key: enclaveKey, dkLen: 32 })
    : blake3(header.subarray(0, 96), { dkLen: 32 });
  if (!constantTimeEqual(header.subarray(96, 128), expectedHeaderMac)) {
    throw new Error(`WAL header MAC mismatch at walSeq=${walSeq}`);
  }
  const payloadEnd = offset + WAL_HEADER_BYTES + payloadLen;
  if (payloadEnd > walBytes.length) {
    return { kind: "truncated_tail" };
  }
  const payload = walBytes.subarray(offset + WAL_HEADER_BYTES, payloadEnd);
  const payloadHash = blake3(payload, { dkLen: 32 });
  if (!constantTimeEqual(header.subarray(64, 96), payloadHash)) {
    throw new Error(`WAL payload hash mismatch at walSeq=${walSeq}`);
  }
  const frameHash = blake3(walBytes.subarray(offset, payloadEnd), {
    dkLen: 32,
  });
  return {
    kind: "frame",
    frame: {
      partitionKind: partCode === 0 ? "space" : "user",
      walSeq,
      committedSeq,
      frameHash,
      wave: decodeWavePayload(payload),
    },
    nextOffset: payloadEnd,
  };
}
