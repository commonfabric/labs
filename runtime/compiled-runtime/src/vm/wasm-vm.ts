/**
 * TypeScript host wrapper for the `#![forbid(unsafe_code)]` Rust/WASM core
 * engine (`artifacts/compiled_runtime_core.wasm`), sharing one compiled
 * `WebAssembly.Module` across `WasmCoreEngine` instances.
 */

import { dirname, fromFileUrl, join } from "@std/path";

import type {
  ConfClassId,
  IntegRecordId,
  RelationId,
  ScalarValue,
  SlotId,
  SsaInstruction,
  SsaValueType,
  StagedOutboxIntent,
  StoredTuple,
  TypedSsaFunction,
} from "../types.ts";

import {
  ByteReader,
  ByteWriter,
  capRightToCode,
  type Decimal128Value,
  decodeBinaryTuple,
  type DecodedTupleSlot,
  encodeBinaryTuple,
  isAsciiString,
  isCapabilityRef,
  isDecimal128Value,
  readCapPayload,
  writeCapPayload,
} from "./tuple-codec.ts";

/** Runtime register or argument value paired with its CFC sidecar labels. */
export interface VmSidecarValue {
  /** Confidentiality class identifier (`ConfClassId`). */
  readonly confId: ConfClassId;

  /** Integrity record identifier (`IntegRecordId`). */
  readonly integId: IntegRecordId;

  /** Scalar or `StoredTuple` runtime payload. */
  readonly value: ScalarValue | StoredTuple;
}

/** Optional host-supplied CFC lattice join, flow, and meet overrides. */
export interface VmLatticeConfig {
  /** Explicit `(a, b, joinedConfId)` join table entries. */
  readonly confJoins?: readonly (readonly [
    ConfClassId,
    ConfClassId,
    ConfClassId,
  ])[];

  /** Explicit `(srcConfId, targetMaxConfId, allowed)` flow entries. */
  readonly confFlows?:
    readonly (readonly [ConfClassId, ConfClassId, boolean])[];

  /** Explicit `(a, b, metIntegId)` integrity meet entries. */
  readonly integMeets?: readonly (readonly [
    IntegRecordId,
    IntegRecordId,
    IntegRecordId,
  ])[];
}

/** Input contract passed to both `WasmCoreEngine` and `ReferenceInterpreter`. */
export interface VmExecutionInput {
  /** Verified `TypedSsaFunction` program to execute. */
  readonly func: TypedSsaFunction;

  /** Deterministic event identifier used by `seeded_rand_u64`. */
  readonly eventId: string;

  /** Commit sequence number stamped onto written tuples and staged outbox. */
  readonly commitSeq?: number;

  /** Positional arguments aligned with `func.paramTypes`. */
  readonly args: readonly VmSidecarValue[];

  /** Initial per-counter-key values for `allocate_seq`. */
  readonly seqCounters?: Readonly<Record<string, number | bigint>>;

  /** Base relation tuples visible to `read_tuple` before `TxOverlay` writes. */
  readonly baseTuples?: readonly StoredTuple[];

  /** Optional host-supplied CFC lattice transition table. */
  readonly lattice?: VmLatticeConfig;
}

/** Primary key deleted inside a handler turn's `TxOverlay`. */
export interface VmDeletedKey {
  /** Owning relation identifier. */
  readonly relationId: RelationId;

  /** Primary key string deleted in the turn. */
  readonly primaryKey: string;
}

/** Deterministic execution outcome returned by both WASM and reference VMs. */
export interface VmExecutionOutput {
  /** `true` when `ret` completed cleanly; `false` when faulted and rolled back. */
  readonly ok: boolean;

  /** Exact instruction fuel consumed before completion or fault. */
  readonly fuelUsed: number;

  /** Returned scalar/tuple value with sidecar when `ok === true`. */
  readonly returnValue?: VmSidecarValue;

  /** Tuples written inside the committed `TxOverlay`, in deterministic key order. */
  readonly writtenTuples: readonly StoredTuple[];

  /** Keys deleted inside the committed `TxOverlay`, in deterministic order. */
  readonly deletedKeys: readonly VmDeletedKey[];

  /** Outbox intents staged cleanly during the turn. */
  readonly stagedOutbox: readonly StagedOutboxIntent[];

  /** Updated sequence counter map after commit (reverted on fault). */
  readonly updatedSeqCounters: Readonly<Record<string, bigint>>;

  /** Deterministic fault record when `ok === false`. */
  readonly fault?: { readonly code: string; readonly message: string };
}

/** Result returned by static `PlanVerifier` checks. */
export type VerifyResult =
  | { readonly ok: true }
  | { readonly ok: false; readonly code: string; readonly message: string };

interface WasmCoreExports {
  readonly memory: WebAssembly.Memory;
  readonly allocInput: (len: number) => number;
  readonly outputPtr: () => number;
  readonly outputLen: () => number;
  readonly wasmVerifyFunction: () => number;
  readonly wasmExecuteFunction: () => number;
  readonly wasmReadTupleSlot: (slotId: number) => number;
  readonly wasmLtHashCreate: () => number;
  readonly wasmLtHashFree: (handle: number) => number;
  readonly wasmLtHashAdd: (handle: number) => number;
  readonly wasmLtHashRemove: (handle: number) => number;
  readonly wasmLtHashDigest: (handle: number) => number;
  readonly wasmBlake3Hash: () => number;
}

const THIS_DIR = dirname(fromFileUrl(import.meta.url));
const DEFAULT_WASM_PATH = join(
  THIS_DIR,
  "..",
  "..",
  "artifacts",
  "compiled_runtime_core.wasm",
);

let sharedModulePromise: Promise<WebAssembly.Module> | undefined;
let sharedModuleByteLength: number | undefined;

/** Returns the filesystem path to `artifacts/compiled_runtime_core.wasm`. */
export function getCompiledRuntimeWasmPath(): string {
  return DEFAULT_WASM_PATH;
}

/** Loads and compiles `compiled_runtime_core.wasm` once per process. */
export function loadCompiledRuntimeWasmModule(): Promise<WebAssembly.Module> {
  if (sharedModulePromise === undefined) {
    sharedModulePromise = Deno.readFile(DEFAULT_WASM_PATH).then((bytes) => {
      sharedModuleByteLength = bytes.byteLength;
      return WebAssembly.compile(new Uint8Array(bytes));
    });
  }
  return sharedModulePromise;
}

/**
 * Stateful 2,048-byte homomorphic `BLAKE3-LtHash` accumulator backed by the
 * safe-Rust WASM core engine.
 */
export class WasmLtHashAccumulator {
  #engine: WasmCoreEngine;
  #handle: number;
  #freed = false;

  /** Constructs an instance bound to `engine` and an allocated WASM handle. */
  constructor(engine: WasmCoreEngine, handle: number) {
    this.#engine = engine;
    this.#handle = handle;
  }

  /** Whether this accumulator handle has already been released. */
  get isFreed(): boolean {
    return this.#freed;
  }

  /** Adds `canonicalBytes` into the accumulator via `O(|Δ|)` BLAKE3-XOF. */
  addElement(canonicalBytes: Uint8Array): void {
    this.#assertLive();
    this.#engine.accessForLtHashAdd(this.#handle, canonicalBytes);
  }

  /** Removes `canonicalBytes` from the accumulator via modular subtraction. */
  removeElement(canonicalBytes: Uint8Array): void {
    this.#assertLive();
    this.#engine.accessForLtHashRemove(this.#handle, canonicalBytes);
  }

  /** Returns the 32-byte BLAKE3 digest of the 2,048-byte accumulator. */
  digestBytes(): Uint8Array {
    this.#assertLive();
    return this.#engine.accessForLtHashDigest(this.#handle);
  }

  /** Returns the lowercase hexadecimal BLAKE3 digest of the accumulator. */
  digestHex(): string {
    return bytesToHex(this.digestBytes());
  }

  /** Releases the underlying WASM accumulator slot. */
  free(): void {
    if (!this.#freed) {
      this.#freed = true;
      this.#engine.accessForLtHashFree(this.#handle);
    }
  }

  /** Releases the accumulator automatically when exiting a `using` block. */
  [Symbol.dispose](): void {
    this.free();
  }

  #assertLive(): void {
    if (this.#freed) {
      throw new Error("WasmLtHashAccumulator has already been freed");
    }
  }
}

/**
 * Host runtime driving the safe-Rust WASM verifier, deterministic SSA VM,
 * single-slot `CFT1` tuple reader, and `BLAKE3-LtHash` accumulator.
 */
export class WasmCoreEngine {
  #exports: WasmCoreExports;

  /** Constructs an instance wrapping a compiled WASM module instance. */
  constructor(instance: WebAssembly.Instance) {
    this.#exports = extractWasmExports(instance);
  }

  /** Instantiates a `WasmCoreEngine` from the shared compiled `.wasm` module. */
  static async create(): Promise<WasmCoreEngine> {
    const mod = await loadCompiledRuntimeWasmModule();
    const instance = await WebAssembly.instantiate(mod, {});
    return new WasmCoreEngine(instance);
  }

  /**
   * Cached `.wasm` byte length and linear memory byte size, exposed for
   * cold-open budget tests.
   */
  get accessForTestingOnly(): {
    readonly moduleByteLength: number | undefined;
    readonly memoryByteLength: number;
  } {
    return {
      moduleByteLength: sharedModuleByteLength,
      memoryByteLength: this.#exports.memory.buffer.byteLength,
    };
  }

  /** Verifies `func` via the Rust `PlanVerifier`. */
  verifyFunction(func: TypedSsaFunction): VerifyResult {
    const w = new ByteWriter();
    encodeSsaFunction(w, func);
    this.#writeInput(w.toUint8Array());
    const status = this.#exports.wasmVerifyFunction();
    const out = this.#readOutput();
    if (status === 1) {
      return { ok: true };
    }
    const r = new ByteReader(out);
    r.readU8(); // 0
    const code = r.readStr();
    const message = r.readStr();
    return { ok: false, code, message };
  }

  /** Executes `input` deterministically inside the Rust `SsaVm`. */
  executeFunction(input: VmExecutionInput): VmExecutionOutput {
    const w = new ByteWriter();
    encodeVmExecutionInput(w, input);
    this.#writeInput(w.toUint8Array());
    this.#exports.wasmExecuteFunction();
    return decodeVmExecutionOutput(this.#readOutput());
  }

  /** Reads one `slotId` from `encodedBytes` via the Rust `O(1)` tuple reader. */
  readTupleSlot(encodedBytes: Uint8Array, slotId: SlotId): DecodedTupleSlot {
    this.#writeInput(encodedBytes);
    const status = this.#exports.wasmReadTupleSlot(slotId);
    const out = this.#readOutput();
    const r = new ByteReader(out);
    if (status === 0) {
      r.readU8();
      const code = r.readStr();
      const message = r.readStr();
      throw new Error(`${code}: ${message}`);
    }
    r.readU8(); // 1
    const readSlotId = r.readU16();
    const confId = r.readU32();
    const integId = r.readU32();
    const lastSlotWriteSeq = Number(r.readU64());
    const hasExp = r.readU8();
    const expiryEpochSec = hasExp === 1 ? Number(r.readU64()) : undefined;
    const decodedScalar = readScalarWireValue(r);
    const meta = expiryEpochSec !== undefined
      ? {
        slotId: readSlotId,
        confId,
        integId,
        lastSlotWriteSeq,
        expiryEpochSec,
      }
      : { slotId: readSlotId, confId, integId, lastSlotWriteSeq };
    return {
      meta,
      value: decodedScalar.value,
      isAscii: decodedScalar.isAscii,
    };
  }

  /** Allocates a new 2,048-byte `WasmLtHashAccumulator`. */
  ltHashCreate(): WasmLtHashAccumulator {
    const handle = this.#exports.wasmLtHashCreate();
    if (handle === 0) {
      throw new Error("Failed to allocate WASM LtHash accumulator");
    }
    return new WasmLtHashAccumulator(this, handle);
  }

  /** Computes a 32-byte BLAKE3 digest via the Rust core. */
  blake3Hash(data: Uint8Array): Uint8Array {
    this.#writeInput(data);
    this.#exports.wasmBlake3Hash();
    return this.#readOutput();
  }

  /** Computes a lowercase hexadecimal BLAKE3 digest via the Rust core. */
  blake3Hex(data: Uint8Array): string {
    return bytesToHex(this.blake3Hash(data));
  }

  /** Internal bridge used by `WasmLtHashAccumulator.addElement()`. */
  accessForLtHashAdd(handle: number, canonicalBytes: Uint8Array): void {
    this.#writeInput(canonicalBytes);
    if (this.#exports.wasmLtHashAdd(handle) === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
  }

  /** Internal bridge used by `WasmLtHashAccumulator.removeElement()`. */
  accessForLtHashRemove(handle: number, canonicalBytes: Uint8Array): void {
    this.#writeInput(canonicalBytes);
    if (this.#exports.wasmLtHashRemove(handle) === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
  }

  /** Internal bridge used by `WasmLtHashAccumulator.digestBytes()`. */
  accessForLtHashDigest(handle: number): Uint8Array {
    if (this.#exports.wasmLtHashDigest(handle) === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
    return this.#readOutput();
  }

  /** Internal bridge used by `WasmLtHashAccumulator.free()`. */
  accessForLtHashFree(handle: number): void {
    this.#exports.wasmLtHashFree(handle);
  }

  #writeInput(bytes: Uint8Array): void {
    const ptr = this.#exports.allocInput(bytes.byteLength);
    if (bytes.byteLength > 0) {
      new Uint8Array(
        this.#exports.memory.buffer,
        ptr,
        bytes.byteLength,
      ).set(bytes);
    }
  }

  #readOutput(): Uint8Array {
    const ptr = this.#exports.outputPtr();
    const len = this.#exports.outputLen();
    return new Uint8Array(this.#exports.memory.buffer, ptr, len).slice();
  }
}

function extractWasmExports(instance: WebAssembly.Instance): WasmCoreExports {
  const ex = instance.exports;
  if (!(ex.memory instanceof WebAssembly.Memory)) {
    throw new Error("WASM module missing memory export");
  }
  return {
    memory: ex.memory,
    allocInput: requireWasmFn(ex.alloc_input, "alloc_input"),
    outputPtr: requireWasmFn(ex.output_ptr, "output_ptr"),
    outputLen: requireWasmFn(ex.output_len, "output_len"),
    wasmVerifyFunction: requireWasmFn(
      ex.wasm_verify_function,
      "wasm_verify_function",
    ),
    wasmExecuteFunction: requireWasmFn(
      ex.wasm_execute_function,
      "wasm_execute_function",
    ),
    wasmReadTupleSlot: requireWasmFn(
      ex.wasm_read_tuple_slot,
      "wasm_read_tuple_slot",
    ),
    wasmLtHashCreate: requireWasmFn(
      ex.wasm_lthash_create,
      "wasm_lthash_create",
    ),
    wasmLtHashFree: requireWasmFn(ex.wasm_lthash_free, "wasm_lthash_free"),
    wasmLtHashAdd: requireWasmFn(ex.wasm_lthash_add, "wasm_lthash_add"),
    wasmLtHashRemove: requireWasmFn(
      ex.wasm_lthash_remove,
      "wasm_lthash_remove",
    ),
    wasmLtHashDigest: requireWasmFn(
      ex.wasm_lthash_digest,
      "wasm_lthash_digest",
    ),
    wasmBlake3Hash: requireWasmFn(ex.wasm_blake3_hash, "wasm_blake3_hash"),
  };
}

function requireWasmFn(
  val: WebAssembly.ExportValue | undefined,
  name: string,
): (...args: number[]) => number {
  if (typeof val !== "function") {
    throw new Error(`WASM module missing function export "${name}"`);
  }
  return val as (...args: number[]) => number;
}

function bytesToHex(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i].toString(16).padStart(2, "0");
  }
  return out;
}

function valueTypeToCode(ty: SsaValueType): number {
  switch (ty) {
    case "null":
      return 0;
    case "bool":
      return 1;
    case "i64":
      return 2;
    case "f64":
      return 3;
    case "decimal128":
      return 4;
    case "utf8":
      return 5;
    case "bytes":
      return 6;
    case "cap_compare":
      return 7;
    case "cap_read":
      return 8;
    case "cap_write":
      return 9;
    case "cap_stream":
      return 10;
    case "tuple":
      return 11;
  }
}

/** Encodes `func` into the binary wire format consumed by `rust/core_types.rs`. */
export function encodeSsaFunction(
  w: ByteWriter,
  func: TypedSsaFunction,
): void {
  w.writeStr(func.name);
  w.writeU8(func.role === "kernel" ? 0 : 1);
  w.writeU32(func.paramTypes.length);
  for (const pt of func.paramTypes) {
    w.writeU8(valueTypeToCode(pt));
  }
  w.writeU8(valueTypeToCode(func.returnType));
  w.writeU32(func.registerCount);
  w.writeU32(func.maxFuel);

  w.writeU32(func.declaredReadRelations.length);
  for (const rel of func.declaredReadRelations) {
    w.writeU32(rel);
  }
  w.writeU32(func.declaredWriteRelations.length);
  for (const rel of func.declaredWriteRelations) {
    w.writeU32(rel);
  }

  w.writeU32(func.instructions.length);
  for (const inst of func.instructions) {
    encodeInstruction(w, inst);
  }
}

function encodeInstruction(w: ByteWriter, inst: SsaInstruction): void {
  switch (inst.op) {
    case "const_null":
      w.writeU8(0);
      w.writeU32(inst.dst);
      break;
    case "const_bool":
      w.writeU8(1);
      w.writeU32(inst.dst);
      w.writeU8(inst.value ? 1 : 0);
      break;
    case "const_i64":
      w.writeU8(2);
      w.writeU32(inst.dst);
      w.writeI64(inst.value);
      break;
    case "const_f64":
      w.writeU8(3);
      w.writeU32(inst.dst);
      w.writeF64(inst.value);
      break;
    case "const_utf8":
      w.writeU8(4);
      w.writeU32(inst.dst);
      w.writeStr(inst.value);
      break;
    case "load_arg":
      w.writeU8(5);
      w.writeU32(inst.dst);
      w.writeU32(inst.argIndex);
      w.writeU8(valueTypeToCode(inst.expectedType));
      break;
    case "add_i64":
      w.writeU8(6);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "sub_i64":
      w.writeU8(7);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "mul_i64":
      w.writeU8(8);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "div_i64":
      w.writeU8(9);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "add_f64":
      w.writeU8(10);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "sub_f64":
      w.writeU8(11);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "mul_f64":
      w.writeU8(12);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "div_f64":
      w.writeU8(13);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "eq":
      w.writeU8(14);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "lt_i64":
      w.writeU8(15);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "le_i64":
      w.writeU8(16);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "and_bool":
      w.writeU8(17);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "or_bool":
      w.writeU8(18);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "not_bool":
      w.writeU8(19);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "str_concat":
      w.writeU8(20);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "str_len_utf16":
      w.writeU8(21);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "str_slice_utf16":
      w.writeU8(22);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU32(inst.start);
      w.writeU32(inst.end);
      break;
    case "regex_extract":
      w.writeU8(23);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeStr(inst.pattern);
      break;
    case "cap_eq":
      w.writeU8(24);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "cap_narrow":
      w.writeU8(25);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU8(capRightToCode(inst.targetRight));
      break;
    case "seeded_rand_u64":
      w.writeU8(26);
      w.writeU32(inst.dst);
      w.writeStr(inst.domainTag);
      break;
    case "allocate_seq":
      w.writeU8(27);
      w.writeU32(inst.dst);
      w.writeStr(inst.counterKey);
      break;
    case "tuple_get":
      w.writeU8(28);
      w.writeU32(inst.dst);
      w.writeU32(inst.tupleReg);
      w.writeU16(inst.slotId);
      w.writeU8(valueTypeToCode(inst.expectedType));
      break;
    case "read_tuple":
      w.writeU8(29);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      break;
    case "write_tuple":
      w.writeU8(30);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      w.writeU32(inst.slotValues.length);
      for (const sv of inst.slotValues) {
        w.writeU16(sv.slotId);
        w.writeU32(sv.reg);
      }
      w.writeU32(inst.targetMaxConfId);
      break;
    case "delete_tuple":
      w.writeU8(31);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      w.writeU32(inst.targetMaxConfId);
      break;
    case "stage_outbox":
      w.writeU8(32);
      w.writeStr(inst.sinkName);
      w.writeU32(inst.destinationReg);
      w.writeU32(inst.payloadReg);
      w.writeU32(inst.idempotencyKeyReg);
      w.writeU32(inst.targetMaxConfId);
      break;
    case "pc_push":
      w.writeU8(33);
      w.writeU32(inst.condReg);
      break;
    case "pc_pop":
      w.writeU8(34);
      break;
    case "select":
      w.writeU8(35);
      w.writeU32(inst.dst);
      w.writeU32(inst.condReg);
      w.writeU32(inst.whenTrueReg);
      w.writeU32(inst.whenFalseReg);
      break;
    case "branch_if_not":
      w.writeU8(36);
      w.writeU32(inst.condReg);
      w.writeU32(inst.targetPc);
      break;
    case "ret":
      w.writeU8(37);
      w.writeU32(inst.src);
      break;
  }
}

function isStoredTuple(value: unknown): value is StoredTuple {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const candidate = value as {
    readonly relationId?: unknown;
    readonly primaryKey?: unknown;
    readonly slots?: unknown;
  };
  return typeof candidate.relationId === "number" &&
    typeof candidate.primaryKey === "string" &&
    Array.isArray(candidate.slots);
}

function writeSidecarValue(w: ByteWriter, sv: VmSidecarValue): void {
  w.writeU32(sv.confId);
  w.writeU32(sv.integId);
  if (isStoredTuple(sv.value)) {
    w.writeU8(9);
    const bytes = sv.value.encodedBytes.length > 0
      ? sv.value.encodedBytes
      : encodeBinaryTuple(sv.value);
    w.writeBytes(bytes);
    return;
  }
  writeScalarWireValue(w, sv.value);
}

function writeScalarWireValue(w: ByteWriter, val: ScalarValue): void {
  if (val === null) {
    w.writeU8(0);
  } else if (typeof val === "boolean") {
    w.writeU8(1);
    w.writeU8(val ? 1 : 0);
  } else if (typeof val === "bigint") {
    w.writeU8(2);
    w.writeI64(val);
  } else if (typeof val === "number") {
    w.writeU8(3);
    w.writeF64(val);
  } else if (isDecimal128Value(val)) {
    w.writeU8(4);
    w.writeI128(val.mantissa);
    w.writeU8(val.scale);
  } else if (typeof val === "string") {
    w.writeU8(5);
    w.writeU8(isAsciiString(val) ? 1 : 0);
    w.writeStr(val);
  } else if (val instanceof Uint8Array) {
    w.writeU8(6);
    w.writeBytes(val);
  } else if (isCapabilityRef(val)) {
    w.writeU8(7);
    writeCapPayload(w, val);
  } else {
    throw new Error(`Unsupported VM scalar value: ${typeof val}`);
  }
}

function readScalarWireValue(
  r: ByteReader,
): { readonly value: ScalarValue; readonly isAscii: boolean } {
  const tag = r.readU8();
  switch (tag) {
    case 0:
      return { value: null, isAscii: false };
    case 1:
      return { value: r.readU8() !== 0, isAscii: false };
    case 2:
      return { value: r.readI64(), isAscii: false };
    case 3:
      return { value: r.readF64(), isAscii: false };
    case 4: {
      const mantissa = r.readI128();
      const scale = r.readU8();
      return {
        value: {
          kind: "decimal128",
          mantissa,
          scale,
        } satisfies Decimal128Value,
        isAscii: false,
      };
    }
    case 5: {
      const isAscii = r.readU8() !== 0;
      return { value: r.readStr(), isAscii };
    }
    case 6:
      return { value: r.readBytes(), isAscii: false };
    case 7:
      return { value: readCapPayload(r), isAscii: false };
    case 8:
      return { value: r.readStr(), isAscii: false };
    default:
      throw new Error(`Invalid scalar wire tag ${tag}`);
  }
}

function readSidecarValue(r: ByteReader): VmSidecarValue {
  const confId = r.readU32();
  const integId = r.readU32();
  const tag = r.readU8();
  if (tag === 9) {
    const raw = r.readBytes();
    return { confId, integId, value: decodeBinaryTuple(raw) };
  }
  const rBack = new ByteReader(
    reconstructTagSlice(tag, r),
  );
  const { value } = readScalarWireValue(rBack);
  return { confId, integId, value };
}

function reconstructTagSlice(tag: number, r: ByteReader): Uint8Array {
  // Fast inline dispatch avoiding copying the rest of the reader buffer.
  switch (tag) {
    case 0:
      return new Uint8Array([0]);
    case 1:
      return new Uint8Array([1, r.readU8()]);
    case 2: {
      const w = new ByteWriter(9);
      w.writeU8(2);
      w.writeI64(r.readI64());
      return w.toUint8Array();
    }
    case 3: {
      const w = new ByteWriter(9);
      w.writeU8(3);
      w.writeF64(r.readF64());
      return w.toUint8Array();
    }
    case 4: {
      const w = new ByteWriter(18);
      w.writeU8(4);
      w.writeI128(r.readI128());
      w.writeU8(r.readU8());
      return w.toUint8Array();
    }
    case 5: {
      const isAscii = r.readU8();
      const s = r.readStr();
      const w = new ByteWriter(8 + s.length);
      w.writeU8(5);
      w.writeU8(isAscii);
      w.writeStr(s);
      return w.toUint8Array();
    }
    case 6: {
      const b = r.readBytes();
      const w = new ByteWriter(5 + b.length);
      w.writeU8(6);
      w.writeBytes(b);
      return w.toUint8Array();
    }
    case 7: {
      const cap = readCapPayload(r);
      const w = new ByteWriter(64);
      w.writeU8(7);
      writeCapPayload(w, cap);
      return w.toUint8Array();
    }
    case 8: {
      const s = r.readStr();
      const w = new ByteWriter(5 + s.length);
      w.writeU8(8);
      w.writeStr(s);
      return w.toUint8Array();
    }
    default:
      throw new Error(`Invalid sidecar wire tag ${tag}`);
  }
}

function encodeVmExecutionInput(w: ByteWriter, input: VmExecutionInput): void {
  encodeSsaFunction(w, input.func);
  w.writeStr(input.eventId);
  w.writeU64(BigInt(input.commitSeq ?? 1));

  w.writeU32(input.args.length);
  for (const arg of input.args) {
    writeSidecarValue(w, arg);
  }

  const seqEntries = Object.entries(input.seqCounters ?? {});
  w.writeU32(seqEntries.length);
  for (const [k, v] of seqEntries) {
    w.writeStr(k);
    w.writeI64(BigInt(v));
  }

  const baseTuples = input.baseTuples ?? [];
  w.writeU32(baseTuples.length);
  for (const t of baseTuples) {
    const bytes = t.encodedBytes.length > 0
      ? t.encodedBytes
      : encodeBinaryTuple(t);
    w.writeBytes(bytes);
  }

  const joins = input.lattice?.confJoins ?? [];
  w.writeU32(joins.length);
  for (const [a, b, j] of joins) {
    w.writeU32(a);
    w.writeU32(b);
    w.writeU32(j);
  }

  const flows = input.lattice?.confFlows ?? [];
  w.writeU32(flows.length);
  for (const [src, max, allowed] of flows) {
    w.writeU32(src);
    w.writeU32(max);
    w.writeU8(allowed ? 1 : 0);
  }

  const meets = input.lattice?.integMeets ?? [];
  w.writeU32(meets.length);
  for (const [a, b, m] of meets) {
    w.writeU32(a);
    w.writeU32(b);
    w.writeU32(m);
  }
}

function decodeVmExecutionOutput(bytes: Uint8Array): VmExecutionOutput {
  const r = new ByteReader(bytes);
  const ok = r.readU8() === 1;
  const fuelUsed = r.readU32();
  if (!ok) {
    const code = r.readStr();
    const message = r.readStr();
    return {
      ok: false,
      fuelUsed,
      writtenTuples: [],
      deletedKeys: [],
      stagedOutbox: [],
      updatedSeqCounters: {},
      fault: { code, message },
    };
  }

  const returnValue = readSidecarValue(r);

  const writtenCount = r.readU32();
  const writtenTuples: StoredTuple[] = [];
  for (let i = 0; i < writtenCount; i++) {
    writtenTuples.push(decodeBinaryTuple(r.readBytes()));
  }

  const deletedCount = r.readU32();
  const deletedKeys: VmDeletedKey[] = [];
  for (let i = 0; i < deletedCount; i++) {
    const relationId = r.readU32();
    const primaryKey = r.readStr();
    deletedKeys.push({ relationId, primaryKey });
  }

  const outboxCount = r.readU32();
  const stagedOutbox: StagedOutboxIntent[] = [];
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
    stagedOutbox.push({
      outboxId,
      stagedAtSeq,
      sinkName,
      destination,
      valueDigest,
      payloadText,
      idempotencyKey,
      payloadConfId,
      payloadIntegId,
    });
  }

  const seqCount = r.readU32();
  const updatedSeqCounters: Record<string, bigint> = {};
  for (let i = 0; i < seqCount; i++) {
    const k = r.readStr();
    const v = r.readI64();
    updatedSeqCounters[k] = v;
  }

  return {
    ok: true,
    fuelUsed,
    returnValue,
    writtenTuples,
    deletedKeys,
    stagedOutbox,
    updatedSeqCounters,
  };
}
