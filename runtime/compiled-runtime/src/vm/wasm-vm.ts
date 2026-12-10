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
  codeToCapRight,
  type Decimal128Value,
  decodeBinaryTuple,
  type DecodedTupleSlot,
  EMPTY_INTEG,
  encodeBinaryTuple,
  isAsciiString,
  isCapabilityRef,
  isDecimal128Value,
  PUBLIC_CONF,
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

/** Result returned by `relationKeysResolver` for a prefix-bounded key scan. */
export interface VmRelationKeyScanResult {
  /** Base primary keys matching the requested `(relationId, prefix)` scan. */
  readonly keys: readonly string[];

  /** Optional scan-level confidentiality class (`PUBLIC_CONF` default). */
  readonly confId?: ConfClassId;

  /** Optional scan-level integrity record (`EMPTY_INTEG` default). */
  readonly integId?: IntegRecordId;
}

/** Pre-resolved `(relationId, prefix, limit)` scan entry passed across the VM wire. */
export interface VmRelationKeyScanEntry extends VmRelationKeyScanResult {
  /** Target relation identifier. */
  readonly relationId: RelationId;

  /** UTF-8 key prefix scanned. */
  readonly prefix: string;

  /** Maximum number of keys requested (`<= 10_000`). */
  readonly limit: number;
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

  /** Base relation tuples visible to `read_tuple` before `TxOverlay` writes. */
  readonly baseTuples?: readonly StoredTuple[];

  /** Optional host-supplied CFC lattice transition table. */
  readonly lattice?: VmLatticeConfig;

  /**
   * Optional on-demand keyed tuple lookup callback invoked when WASM or
   * reference execution suspends on `NeedsTuple(relationId, primaryKey)`.
   */
  readonly tupleResolver?: (
    relationId: RelationId,
    primaryKey: string,
  ) => StoredTuple | undefined;

  /** Keys already confirmed absent during on-demand tuple resolution. */
  readonly knownMissingKeys?: readonly {
    readonly relationId: RelationId;
    readonly primaryKey: string;
  }[];

  /** Whether missing base tuples suspend with `NeedsTuple` instead of immediate fault/false. */
  readonly onDemandReads?: boolean;

  /** Optional authenticated caller DID returned for current-turn `tuple_author_did` writes. */
  readonly callerDid?: string;

  /** Confidentiality classes (`ConfClassId`) for which the caller holds clearance. */
  readonly clearedConfIds?: readonly ConfClassId[];

  /**
   * Optional on-demand prefix scan callback invoked when execution suspends on
   * `NeedsRelationKeys(relationId, prefix, limit)`.
   */
  readonly relationKeysResolver?: (
    relationId: RelationId,
    prefix: string,
    limit: number,
  ) => VmRelationKeyScanResult;

  /** Pre-resolved `(relationId, prefix, limit)` key scans supplied to a VM run. */
  readonly relationKeyScans?: readonly VmRelationKeyScanEntry[];
}

/** Alias for `VmExecutionInput` accepted by `executeFunction`. */
export type ExecuteFunctionInput = VmExecutionInput;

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

  /** Deterministic fault record when `ok === false`. */
  readonly fault?: {
    readonly code: string;
    readonly message: string;
    readonly confId?: ConfClassId;
  };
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

const MAX_TUPLE_RESOLUTION_ITERATIONS = 128;

const THIS_DIR = dirname(fromFileUrl(import.meta.url));
const DEFAULT_WASM_PATH = join(
  THIS_DIR,
  "..",
  "..",
  "artifacts",
  "compiled_runtime_core.wasm",
);

let sharedModulePromise: Promise<WebAssembly.Module> | undefined;
let sharedCompiledModule: WebAssembly.Module | undefined;
let sharedModuleByteLength: number | undefined;

/** Returns the filesystem path to `artifacts/compiled_runtime_core.wasm`. */
export function getCompiledRuntimeWasmPath(): string {
  return DEFAULT_WASM_PATH;
}

/** Loads and compiles `compiled_runtime_core.wasm` once per process. */
export function loadCompiledRuntimeWasmModule(): Promise<WebAssembly.Module> {
  if (sharedModulePromise === undefined) {
    sharedModulePromise = Deno.readFile(DEFAULT_WASM_PATH).then(
      async (bytes) => {
        sharedModuleByteLength = bytes.byteLength;
        const compiled = await WebAssembly.compile(new Uint8Array(bytes));
        sharedCompiledModule = compiled;
        return compiled;
      },
    );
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
  #module: WebAssembly.Module | undefined;
  #exports: WasmCoreExports;

  /** Constructs an instance wrapping a compiled WASM module instance. */
  constructor(instance: WebAssembly.Instance, module?: WebAssembly.Module) {
    this.#module = module ?? sharedCompiledModule;
    this.#exports = extractWasmExports(instance);
  }

  /** Instantiates a `WasmCoreEngine` from the shared compiled `.wasm` module. */
  static async create(): Promise<WasmCoreEngine> {
    const mod = await loadCompiledRuntimeWasmModule();
    const instance = await WebAssembly.instantiate(mod, {});
    return new WasmCoreEngine(instance, mod);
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

  /**
   * Returns the shared `.wasm` binary byte size and this instance's current
   * WebAssembly linear memory byte length.
   */
  memoryMetrics(): {
    readonly moduleByteLength: number | undefined;
    readonly linearMemoryByteLength: number;
  } {
    return {
      moduleByteLength: sharedModuleByteLength,
      linearMemoryByteLength: this.#exports.memory.buffer.byteLength,
    };
  }

  /** Verifies `func` via the Rust `PlanVerifier`. */
  verifyFunction(func: TypedSsaFunction): VerifyResult {
    const w = new ByteWriter();
    encodeSsaFunction(w, func);
    const payload = w.toUint8Array();
    let status: number;
    let out: Uint8Array;
    try {
      this.#writeInput(payload);
      status = this.#exports.wasmVerifyFunction();
      out = this.#readOutput();
    } catch (err) {
      this.#recoverFromTrap();
      if (err instanceof WebAssembly.RuntimeError) {
        return {
          ok: false,
          code: "WasmTrap",
          message: err.message || "WebAssembly runtime trap",
        };
      }
      throw err;
    }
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
    const onDemandReads = input.onDemandReads ??
      (input.tupleResolver !== undefined);
    const workingBaseTuples: StoredTuple[] = [...(input.baseTuples ?? [])];
    const workingKnownMissing: {
      readonly relationId: RelationId;
      readonly primaryKey: string;
    }[] = [...(input.knownMissingKeys ?? [])];
    const workingRelationKeyScans: VmRelationKeyScanEntry[] = [
      ...(input.relationKeyScans ?? []),
    ];

    const funcBytes = getCachedEncodedFunction(input.func);
    for (let iter = 0; iter <= MAX_TUPLE_RESOLUTION_ITERATIONS; iter++) {
      const w = new ByteWriter(funcBytes.length + 512);
      encodeVmExecutionInput(
        w,
        {
          ...input,
          baseTuples: workingBaseTuples,
          knownMissingKeys: workingKnownMissing,
          relationKeyScans: workingRelationKeyScans,
          onDemandReads,
        },
        funcBytes,
      );
      const payload = w.toUint8Array();
      let outcome: DecodedVmWireOutcome;
      try {
        this.#writeInput(payload);
        this.#exports.wasmExecuteFunction();
        outcome = decodeVmWireOutcome(this.#readOutput());
      } catch (err) {
        this.#recoverFromTrap();
        if (err instanceof WebAssembly.RuntimeError) {
          return {
            ok: false,
            fuelUsed: 0,
            writtenTuples: [],
            deletedKeys: [],
            stagedOutbox: [],
            fault: {
              code: "WasmTrap",
              message: err.message || "WebAssembly runtime trap",
            },
          };
        }
        throw err;
      }
      if (outcome.kind === "done") {
        return outcome.output;
      }
      if (outcome.kind === "needs_tuple") {
        if (!onDemandReads || input.tupleResolver === undefined) {
          return {
            ok: false,
            fuelUsed: outcome.fuelUsed,
            writtenTuples: [],
            deletedKeys: [],
            stagedOutbox: [],
            fault: {
              code: "NeedsTuple",
              message:
                `missing tuple (${outcome.relationId}, ${outcome.primaryKey})`,
            },
          };
        }
        if (iter === MAX_TUPLE_RESOLUTION_ITERATIONS) {
          return {
            ok: false,
            fuelUsed: outcome.fuelUsed,
            writtenTuples: [],
            deletedKeys: [],
            stagedOutbox: [],
            fault: {
              code: "TupleResolutionLimitExceeded",
              message: "exceeded 128 on-demand tuple resolution iterations",
            },
          };
        }
        const resolved = input.tupleResolver(
          outcome.relationId,
          outcome.primaryKey,
        );
        if (resolved !== undefined) {
          workingBaseTuples.push(resolved);
          if (
            resolved.relationId !== outcome.relationId ||
            resolved.primaryKey !== outcome.primaryKey
          ) {
            workingKnownMissing.push({
              relationId: outcome.relationId,
              primaryKey: outcome.primaryKey,
            });
          }
        } else {
          workingKnownMissing.push({
            relationId: outcome.relationId,
            primaryKey: outcome.primaryKey,
          });
        }
        continue;
      }
      if (iter === MAX_TUPLE_RESOLUTION_ITERATIONS) {
        return {
          ok: false,
          fuelUsed: outcome.fuelUsed,
          writtenTuples: [],
          deletedKeys: [],
          stagedOutbox: [],
          fault: {
            code: "TupleResolutionLimitExceeded",
            message: "exceeded 128 on-demand tuple resolution iterations",
          },
        };
      }
      const scanRes = input.relationKeysResolver?.(
        outcome.relationId,
        outcome.prefix,
        outcome.limit,
      ) ?? { keys: [] };
      workingRelationKeyScans.push({
        relationId: outcome.relationId,
        prefix: outcome.prefix,
        limit: outcome.limit,
        keys: scanRes.keys,
        confId: scanRes.confId ?? PUBLIC_CONF,
        integId: scanRes.integId ?? EMPTY_INTEG,
      });
    }

    return {
      ok: false,
      fuelUsed: 0,
      writtenTuples: [],
      deletedKeys: [],
      stagedOutbox: [],
      fault: {
        code: "TupleResolutionLimitExceeded",
        message: "exceeded 128 on-demand tuple resolution iterations",
      },
    };
  }

  /** Reads one `slotId` from `encodedBytes` via the Rust `O(1)` tuple reader. */
  readTupleSlot(encodedBytes: Uint8Array, slotId: SlotId): DecodedTupleSlot {
    let status: number;
    let out: Uint8Array;
    try {
      this.#writeInput(encodedBytes);
      status = this.#exports.wasmReadTupleSlot(slotId);
      out = this.#readOutput();
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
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
    let handle: number;
    try {
      handle = this.#exports.wasmLtHashCreate();
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
    if (handle === 0) {
      throw new Error("Failed to allocate WASM LtHash accumulator");
    }
    return new WasmLtHashAccumulator(this, handle);
  }

  /** Computes a 32-byte BLAKE3 digest via the Rust core. */
  blake3Hash(data: Uint8Array): Uint8Array {
    try {
      this.#writeInput(data);
      this.#exports.wasmBlake3Hash();
      return this.#readOutput();
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
  }

  /** Computes a lowercase hexadecimal BLAKE3 digest via the Rust core. */
  blake3Hex(data: Uint8Array): string {
    return bytesToHex(this.blake3Hash(data));
  }

  /** Internal bridge used by `WasmLtHashAccumulator.addElement()`. */
  accessForLtHashAdd(handle: number, canonicalBytes: Uint8Array): void {
    let status: number;
    try {
      this.#writeInput(canonicalBytes);
      status = this.#exports.wasmLtHashAdd(handle);
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
    if (status === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
  }

  /** Internal bridge used by `WasmLtHashAccumulator.removeElement()`. */
  accessForLtHashRemove(handle: number, canonicalBytes: Uint8Array): void {
    let status: number;
    try {
      this.#writeInput(canonicalBytes);
      status = this.#exports.wasmLtHashRemove(handle);
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
    if (status === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
  }

  /** Internal bridge used by `WasmLtHashAccumulator.digestBytes()`. */
  accessForLtHashDigest(handle: number): Uint8Array {
    let status: number;
    let out: Uint8Array;
    try {
      status = this.#exports.wasmLtHashDigest(handle);
      out = status === 0 ? new Uint8Array(0) : this.#readOutput();
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
    if (status === 0) {
      throw new Error(`Invalid WASM LtHash handle ${handle}`);
    }
    return out;
  }

  /** Internal bridge used by `WasmLtHashAccumulator.free()`. */
  accessForLtHashFree(handle: number): void {
    try {
      this.#exports.wasmLtHashFree(handle);
    } catch (err) {
      this.#recoverFromTrap();
      throw err;
    }
  }

  #recoverFromTrap(): void {
    if (this.#module !== undefined) {
      const freshInstance = new WebAssembly.Instance(this.#module, {});
      this.#exports = extractWasmExports(freshInstance);
    }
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

function codeToValueType(code: number): SsaValueType {
  switch (code) {
    case 0:
      return "null";
    case 1:
      return "bool";
    case 2:
      return "i64";
    case 3:
      return "f64";
    case 4:
      return "decimal128";
    case 5:
      return "utf8";
    case 6:
      return "bytes";
    case 7:
      return "cap_compare";
    case 8:
      return "cap_read";
    case 9:
      return "cap_write";
    case 10:
      return "cap_stream";
    case 11:
      return "tuple";
    default:
      throw new Error(`Invalid SsaValueType wire tag ${code}`);
  }
}

/** Decodes a `TypedSsaFunction` from its binary wire representation. */
export function decodeSsaFunction(r: ByteReader): TypedSsaFunction {
  const name = r.readStr();
  const roleCode = r.readU8();
  if (roleCode !== 0 && roleCode !== 1) {
    throw new Error(`Invalid FunctionRole wire tag ${roleCode}`);
  }
  const role = roleCode === 0 ? "kernel" : "handler";
  const paramCount = r.readU32();
  const paramTypes: SsaValueType[] = [];
  for (let i = 0; i < paramCount; i++) {
    paramTypes.push(codeToValueType(r.readU8()));
  }
  const returnType = codeToValueType(r.readU8());
  const registerCount = r.readU32();
  const maxFuel = r.readU32();

  const readRelCount = r.readU32();
  const declaredReadRelations: RelationId[] = [];
  for (let i = 0; i < readRelCount; i++) {
    declaredReadRelations.push(r.readU32());
  }
  const writeRelCount = r.readU32();
  const declaredWriteRelations: RelationId[] = [];
  for (let i = 0; i < writeRelCount; i++) {
    declaredWriteRelations.push(r.readU32());
  }

  const instCount = r.readU32();
  const instructions: SsaInstruction[] = [];
  for (let i = 0; i < instCount; i++) {
    instructions.push(decodeInstruction(r));
  }

  return {
    name,
    role,
    paramTypes,
    returnType,
    registerCount,
    maxFuel,
    declaredReadRelations,
    declaredWriteRelations,
    instructions,
  };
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
    case "tuple_get":
      w.writeU8(27);
      w.writeU32(inst.dst);
      w.writeU32(inst.tupleReg);
      w.writeU16(inst.slotId);
      w.writeU8(valueTypeToCode(inst.expectedType));
      break;
    case "read_tuple":
      w.writeU8(28);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      break;
    case "write_tuple":
      w.writeU8(29);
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
      w.writeU8(30);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      w.writeU32(inst.targetMaxConfId);
      break;
    case "stage_outbox":
      w.writeU8(31);
      w.writeStr(inst.sinkName);
      w.writeU32(inst.destinationReg);
      w.writeU32(inst.payloadReg);
      w.writeU32(inst.idempotencyKeyReg);
      w.writeU32(inst.targetMaxConfId);
      break;
    case "pc_push":
      w.writeU8(32);
      w.writeU32(inst.condReg);
      break;
    case "pc_pop":
      w.writeU8(33);
      break;
    case "select":
      w.writeU8(34);
      w.writeU32(inst.dst);
      w.writeU32(inst.condReg);
      w.writeU32(inst.whenTrueReg);
      w.writeU32(inst.whenFalseReg);
      break;
    case "branch_if_not":
      w.writeU8(35);
      w.writeU32(inst.condReg);
      w.writeU32(inst.targetPc);
      break;
    case "ret":
      w.writeU8(36);
      w.writeU32(inst.src);
      break;
    case "tuple_exists":
      w.writeU8(37);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      break;
    case "tuple_slot_is_null":
      w.writeU8(38);
      w.writeU32(inst.dst);
      w.writeU32(inst.tupleReg);
      w.writeU16(inst.slotId);
      break;
    case "arg_is_null":
      w.writeU8(39);
      w.writeU32(inst.dst);
      w.writeU32(inst.argIndex);
      break;
    case "assert_true":
      w.writeU8(40);
      w.writeU32(inst.condReg);
      w.writeStr(inst.errorCode);
      w.writeStr(inst.message);
      break;
    case "str_trim":
      w.writeU8(41);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "str_to_lower":
      w.writeU8(42);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "i64_to_utf8":
      w.writeU8(43);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "utf8_to_i64":
      w.writeU8(44);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "regex_extract_all":
      w.writeU8(45);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeStr(inst.pattern);
      break;
    case "str_split_count":
      w.writeU8(46);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeStr(inst.sep);
      break;
    case "str_split_at":
      w.writeU8(47);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeStr(inst.sep);
      w.writeU32(inst.indexReg);
      break;
    case "mint_cap":
      w.writeU8(49);
      w.writeU32(inst.dst);
      w.writeU32(inst.targetSpaceReg);
      w.writeStr(inst.domainTag);
      w.writeU8(capRightToCode(inst.right));
      break;
    case "cap_handle_id":
      w.writeU8(50);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "cap_target_space":
      w.writeU8(51);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "make_tuple":
      w.writeU8(52);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      w.writeU32(inst.slotValues.length);
      for (const sv of inst.slotValues) {
        w.writeU16(sv.slotId);
        w.writeU32(sv.reg);
      }
      break;
    case "rem_i64":
      w.writeU8(53);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "lt_f64":
      w.writeU8(54);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "le_f64":
      w.writeU8(55);
      w.writeU32(inst.dst);
      w.writeU32(inst.lhs);
      w.writeU32(inst.rhs);
      break;
    case "i64_to_f64":
      w.writeU8(56);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "f64_to_i64":
      w.writeU8(57);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "regex_match":
      w.writeU8(58);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeStr(inst.pattern);
      break;
    case "str_grapheme_count":
      w.writeU8(59);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      break;
    case "str_grapheme_at":
      w.writeU8(60);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU32(inst.indexReg);
      break;
    case "str_codepoint_slice":
      w.writeU8(61);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU32(inst.startReg);
      w.writeU32(inst.endReg);
      break;
    case "str_index_of":
      w.writeU8(62);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU32(inst.needleReg);
      break;
    case "str_replace_all":
      w.writeU8(63);
      w.writeU32(inst.dst);
      w.writeU32(inst.src);
      w.writeU32(inst.fromReg);
      w.writeU32(inst.toReg);
      break;
    case "relation_keys":
      w.writeU8(64);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.prefixReg);
      w.writeU32(inst.limit);
      break;
    case "tuple_author_did":
      w.writeU8(65);
      w.writeU32(inst.dst);
      w.writeU32(inst.relationId);
      w.writeU32(inst.keyReg);
      break;
    case "caller_has_clearance":
      w.writeU8(66);
      w.writeU32(inst.dst);
      w.writeU32(inst.confId);
      break;
  }
}

function decodeSlotWrites(
  r: ByteReader,
): { readonly slotId: SlotId; readonly reg: number }[] {
  const count = r.readU32();
  const out: { readonly slotId: SlotId; readonly reg: number }[] = [];
  for (let i = 0; i < count; i++) {
    out.push({ slotId: r.readU16(), reg: r.readU32() });
  }
  return out;
}

function decodeInstruction(r: ByteReader): SsaInstruction {
  const op = r.readU8();
  switch (op) {
    case 0:
      return { op: "const_null", dst: r.readU32() };
    case 1:
      return { op: "const_bool", dst: r.readU32(), value: r.readU8() !== 0 };
    case 2:
      return { op: "const_i64", dst: r.readU32(), value: r.readI64() };
    case 3:
      return { op: "const_f64", dst: r.readU32(), value: r.readF64() };
    case 4:
      return { op: "const_utf8", dst: r.readU32(), value: r.readStr() };
    case 5:
      return {
        op: "load_arg",
        dst: r.readU32(),
        argIndex: r.readU32(),
        expectedType: codeToValueType(r.readU8()),
      };
    case 6:
      return {
        op: "add_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 7:
      return {
        op: "sub_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 8:
      return {
        op: "mul_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 9:
      return {
        op: "div_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 10:
      return {
        op: "add_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 11:
      return {
        op: "sub_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 12:
      return {
        op: "mul_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 13:
      return {
        op: "div_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 14:
      return { op: "eq", dst: r.readU32(), lhs: r.readU32(), rhs: r.readU32() };
    case 15:
      return {
        op: "lt_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 16:
      return {
        op: "le_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 17:
      return {
        op: "and_bool",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 18:
      return {
        op: "or_bool",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 19:
      return { op: "not_bool", dst: r.readU32(), src: r.readU32() };
    case 20:
      return {
        op: "str_concat",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 21:
      return { op: "str_len_utf16", dst: r.readU32(), src: r.readU32() };
    case 22:
      return {
        op: "str_slice_utf16",
        dst: r.readU32(),
        src: r.readU32(),
        start: r.readU32(),
        end: r.readU32(),
      };
    case 23:
      return {
        op: "regex_extract",
        dst: r.readU32(),
        src: r.readU32(),
        pattern: r.readStr(),
      };
    case 24:
      return {
        op: "cap_eq",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 25: {
      const dst = r.readU32();
      const src = r.readU32();
      const targetRight = codeToCapRight(r.readU8());
      if (targetRight !== "compare" && targetRight !== "read") {
        throw new Error(`Invalid cap_narrow targetRight ${targetRight}`);
      }
      return { op: "cap_narrow", dst, src, targetRight };
    }
    case 26:
      return {
        op: "seeded_rand_u64",
        dst: r.readU32(),
        domainTag: r.readStr(),
      };
    case 27:
      return {
        op: "tuple_get",
        dst: r.readU32(),
        tupleReg: r.readU32(),
        slotId: r.readU16(),
        expectedType: codeToValueType(r.readU8()),
      };
    case 28:
      return {
        op: "read_tuple",
        dst: r.readU32(),
        relationId: r.readU32(),
        keyReg: r.readU32(),
      };
    case 29: {
      const relationId = r.readU32();
      const keyReg = r.readU32();
      const slotValues = decodeSlotWrites(r);
      const targetMaxConfId = r.readU32();
      return {
        op: "write_tuple",
        relationId,
        keyReg,
        slotValues,
        targetMaxConfId,
      };
    }
    case 30:
      return {
        op: "delete_tuple",
        relationId: r.readU32(),
        keyReg: r.readU32(),
        targetMaxConfId: r.readU32(),
      };
    case 31:
      return {
        op: "stage_outbox",
        sinkName: r.readStr(),
        destinationReg: r.readU32(),
        payloadReg: r.readU32(),
        idempotencyKeyReg: r.readU32(),
        targetMaxConfId: r.readU32(),
      };
    case 32:
      return { op: "pc_push", condReg: r.readU32() };
    case 33:
      return { op: "pc_pop" };
    case 34:
      return {
        op: "select",
        dst: r.readU32(),
        condReg: r.readU32(),
        whenTrueReg: r.readU32(),
        whenFalseReg: r.readU32(),
      };
    case 35:
      return {
        op: "branch_if_not",
        condReg: r.readU32(),
        targetPc: r.readU32(),
      };
    case 36:
      return { op: "ret", src: r.readU32() };
    case 37:
      return {
        op: "tuple_exists",
        dst: r.readU32(),
        relationId: r.readU32(),
        keyReg: r.readU32(),
      };
    case 38:
      return {
        op: "tuple_slot_is_null",
        dst: r.readU32(),
        tupleReg: r.readU32(),
        slotId: r.readU16(),
      };
    case 39:
      return { op: "arg_is_null", dst: r.readU32(), argIndex: r.readU32() };
    case 40:
      return {
        op: "assert_true",
        condReg: r.readU32(),
        errorCode: r.readStr(),
        message: r.readStr(),
      };
    case 41:
      return { op: "str_trim", dst: r.readU32(), src: r.readU32() };
    case 42:
      return { op: "str_to_lower", dst: r.readU32(), src: r.readU32() };
    case 43:
      return { op: "i64_to_utf8", dst: r.readU32(), src: r.readU32() };
    case 44:
      return { op: "utf8_to_i64", dst: r.readU32(), src: r.readU32() };
    case 45:
      return {
        op: "regex_extract_all",
        dst: r.readU32(),
        src: r.readU32(),
        pattern: r.readStr(),
      };
    case 46:
      return {
        op: "str_split_count",
        dst: r.readU32(),
        src: r.readU32(),
        sep: r.readStr(),
      };
    case 47:
      return {
        op: "str_split_at",
        dst: r.readU32(),
        src: r.readU32(),
        sep: r.readStr(),
        indexReg: r.readU32(),
      };
    case 49:
      return {
        op: "mint_cap",
        dst: r.readU32(),
        targetSpaceReg: r.readU32(),
        domainTag: r.readStr(),
        right: codeToCapRight(r.readU8()),
      };
    case 50:
      return { op: "cap_handle_id", dst: r.readU32(), src: r.readU32() };
    case 51:
      return { op: "cap_target_space", dst: r.readU32(), src: r.readU32() };
    case 52:
      return {
        op: "make_tuple",
        dst: r.readU32(),
        relationId: r.readU32(),
        keyReg: r.readU32(),
        slotValues: decodeSlotWrites(r),
      };
    case 53:
      return {
        op: "rem_i64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 54:
      return {
        op: "lt_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 55:
      return {
        op: "le_f64",
        dst: r.readU32(),
        lhs: r.readU32(),
        rhs: r.readU32(),
      };
    case 56:
      return { op: "i64_to_f64", dst: r.readU32(), src: r.readU32() };
    case 57:
      return { op: "f64_to_i64", dst: r.readU32(), src: r.readU32() };
    case 58:
      return {
        op: "regex_match",
        dst: r.readU32(),
        src: r.readU32(),
        pattern: r.readStr(),
      };
    case 59:
      return { op: "str_grapheme_count", dst: r.readU32(), src: r.readU32() };
    case 60:
      return {
        op: "str_grapheme_at",
        dst: r.readU32(),
        src: r.readU32(),
        indexReg: r.readU32(),
      };
    case 61:
      return {
        op: "str_codepoint_slice",
        dst: r.readU32(),
        src: r.readU32(),
        startReg: r.readU32(),
        endReg: r.readU32(),
      };
    case 62:
      return {
        op: "str_index_of",
        dst: r.readU32(),
        src: r.readU32(),
        needleReg: r.readU32(),
      };
    case 63:
      return {
        op: "str_replace_all",
        dst: r.readU32(),
        src: r.readU32(),
        fromReg: r.readU32(),
        toReg: r.readU32(),
      };
    case 64:
      return {
        op: "relation_keys",
        dst: r.readU32(),
        relationId: r.readU32(),
        prefixReg: r.readU32(),
        limit: r.readU32(),
      };
    case 65:
      return {
        op: "tuple_author_did",
        dst: r.readU32(),
        relationId: r.readU32(),
        keyReg: r.readU32(),
      };
    case 66:
      return {
        op: "caller_has_clearance",
        dst: r.readU32(),
        confId: r.readU32(),
      };
    default:
      throw new Error(`Unknown SSA instruction opcode ${op}`);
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

const ENCODED_FUNC_CACHE = new WeakMap<TypedSsaFunction, Uint8Array>();

function getCachedEncodedFunction(func: TypedSsaFunction): Uint8Array {
  let cached = ENCODED_FUNC_CACHE.get(func);
  if (cached === undefined) {
    const fw = new ByteWriter(128 + func.instructions.length * 16);
    encodeSsaFunction(fw, func);
    cached = fw.toUint8Array();
    ENCODED_FUNC_CACHE.set(func, cached);
  }
  return cached;
}

function encodeVmExecutionInput(
  w: ByteWriter,
  input: VmExecutionInput,
  preEncodedFunc?: Uint8Array,
): void {
  w.writeRaw(preEncodedFunc ?? getCachedEncodedFunction(input.func));
  w.writeStr(input.eventId);
  w.writeU64(BigInt(input.commitSeq ?? 1));

  w.writeU32(input.args.length);
  for (const arg of input.args) {
    writeSidecarValue(w, arg);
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

  const onDemandReads = input.onDemandReads ??
    (input.tupleResolver !== undefined);
  w.writeU8(onDemandReads ? 1 : 0);
  const missing = input.knownMissingKeys ?? [];
  w.writeU32(missing.length);
  for (const entry of missing) {
    w.writeU32(entry.relationId);
    w.writeStr(entry.primaryKey);
  }

  w.writeStr(input.callerDid ?? "");
  const cleared = input.clearedConfIds ?? [];
  w.writeU32(cleared.length);
  for (const confId of cleared) {
    w.writeU32(confId);
  }
  const scans = input.relationKeyScans ?? [];
  w.writeU32(scans.length);
  for (const scan of scans) {
    w.writeU32(scan.relationId);
    w.writeStr(scan.prefix);
    w.writeU32(scan.limit);
    w.writeU32(scan.keys.length);
    for (const key of scan.keys) {
      w.writeStr(key);
    }
    w.writeU32(scan.confId ?? PUBLIC_CONF);
    w.writeU32(scan.integId ?? EMPTY_INTEG);
  }
}

type DecodedVmWireOutcome =
  | { readonly kind: "done"; readonly output: VmExecutionOutput }
  | {
    readonly kind: "needs_tuple";
    readonly fuelUsed: number;
    readonly relationId: RelationId;
    readonly primaryKey: string;
  }
  | {
    readonly kind: "needs_relation_keys";
    readonly fuelUsed: number;
    readonly relationId: RelationId;
    readonly prefix: string;
    readonly limit: number;
  };

function decodeVmWireOutcome(bytes: Uint8Array): DecodedVmWireOutcome {
  const r = new ByteReader(bytes);
  const status = r.readU8();
  const fuelUsed = r.readU32();
  if (status === 2) {
    const relationId = r.readU32();
    const primaryKey = r.readStr();
    return { kind: "needs_tuple", fuelUsed, relationId, primaryKey };
  }
  if (status === 3) {
    const relationId = r.readU32();
    const prefix = r.readStr();
    const limit = r.readU32();
    return {
      kind: "needs_relation_keys",
      fuelUsed,
      relationId,
      prefix,
      limit,
    };
  }
  if (status !== 1) {
    const code = r.readStr();
    const message = r.readStr();
    const confId = r.readU32();
    return {
      kind: "done",
      output: {
        ok: false,
        fuelUsed,
        writtenTuples: [],
        deletedKeys: [],
        stagedOutbox: [],
        fault: confId !== 0 ? { code, message, confId } : { code, message },
      },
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

  return {
    kind: "done",
    output: {
      ok: true,
      fuelUsed,
      returnValue,
      writtenTuples,
      deletedKeys,
      stagedOutbox,
    },
  };
}
