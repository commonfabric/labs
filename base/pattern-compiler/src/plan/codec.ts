/** Frame boundaries and identities for the canonical compiled-row plan. */

import { createHasher, sha256 } from "@commonfabric/content-hash";

import {
  type DebugFrame,
  debugFrame,
  type ExecutablePlan,
  executablePlan,
  type PlanHash,
} from "./schema.ts";
import { findFunctionLocalType } from "./stored-types.ts";
import {
  compareBytes,
  fixedBytes,
  PlanCodecError,
  Reader,
  Writer,
} from "./wire.ts";

const MAGIC = Uint8Array.of(0x43, 0x52, 0x50, 0x4c, 1); // CRPL v1
const DEBUG_DOMAIN = Uint8Array.of(0x43, 0x52, 0x44, 0x42, 1); // CRDB v1
const digest = fixedBytes(32);

/** An executable plan and its optional diagnostic attachment. */
export interface Plan {
  readonly executable: ExecutablePlan;
  readonly debug?: DebugFrame;
}

/** Canonical executable bytes and their SHA-256 digest. */
export interface EncodedExecutablePlan {
  readonly bytes: Uint8Array<ArrayBuffer>;
  readonly planHash: PlanHash;
}

/** Canonical debug attachment bytes and their plan-bound digest. */
export interface EncodedDebugFrame {
  readonly bytes: Uint8Array<ArrayBuffer>;
  readonly debugHash: Uint8Array;
}

/** Canonical complete plan bytes and the identities of its frames. */
export interface EncodedPlan extends EncodedExecutablePlan {
  readonly debugHash: Uint8Array | undefined;
}

/** Encodes the executable and computes its SHA-256 identity. */
export function encodeExecutablePlan(
  plan: ExecutablePlan,
): EncodedExecutablePlan {
  const bytes = executableWriter(plan).finish();
  return { bytes, planHash: sha256(bytes) };
}

/** Decodes one entire canonical executable frame. */
export function decodeExecutablePlan(bytes: Uint8Array): ExecutablePlan {
  const reader = executableReader(bytes);
  const plan = executablePlan.read(reader);
  reader.finish();
  checkStoredTypes(reader, plan);
  return plan;
}

/** Encodes the complete optional-debug suffix with its presence tag set. */
export function encodeDebugFrame(
  debug: DebugFrame,
  planHash: PlanHash,
): EncodedDebugFrame {
  const writer = new Writer();
  const debugHash = writeDebug(writer, debug, planHash);
  return { bytes: writer.finish(), debugHash };
}

/** Decodes a debug suffix and verifies its binding to the supplied executable hash. */
export function decodeDebugFrame(
  bytes: Uint8Array,
  planHash: PlanHash,
): DebugFrame {
  const reader = new Reader(bytes);
  const tag = reader.tag();
  if (tag !== 1) reader.fail("UnknownTag", String(tag));
  const debug = readDebug(reader, planHash);
  reader.finish();
  return debug;
}

/** Encodes a complete plan under the shared executable and debug limits. */
export function encodePlan(plan: Plan): EncodedPlan {
  const writer = executableWriter(plan.executable);
  const planHash = sha256(writer.view());
  let debugHash: Uint8Array | undefined;
  if (plan.debug === undefined) {
    writer.tag(0);
  } else {
    debugHash = writeDebug(writer, plan.debug, planHash);
  }
  return { bytes: writer.finish(), planHash, debugHash };
}

/** Decodes a complete plan and verifies any appended debug hash. */
export function decodePlan(bytes: Uint8Array): Plan {
  const reader = executableReader(bytes);
  const executable = executablePlan.read(reader);
  const executableBytes = reader.view(0);
  const tag = reader.tag();
  let debug: DebugFrame | undefined;
  if (tag === 1) debug = readDebug(reader, sha256(executableBytes));
  else if (tag !== 0) reader.fail("UnknownTag", String(tag));
  reader.finish();
  checkStoredTypes(reader, executable);
  return { executable, debug };
}

function executableWriter(plan: ExecutablePlan): Writer {
  const writer = new Writer();
  writer.bytes(MAGIC);
  executablePlan.write(writer, plan);
  checkStoredTypes(writer, plan);
  return writer;
}

function executableReader(bytes: Uint8Array): Reader {
  const reader = new Reader(bytes);
  for (const [offset, expected] of MAGIC.entries()) {
    if (bytes[offset] !== expected) {
      throw new PlanCodecError("InvalidMagic", offset);
    }
  }
  reader.bytes(MAGIC.length);
  return reader;
}

function checkStoredTypes(
  cursor: Reader | Writer,
  plan: ExecutablePlan,
): void {
  const forbidden = findFunctionLocalType(plan);
  if (forbidden !== undefined) {
    cursor.fail("FunctionLocalType", String(forbidden));
  }
}

function debugDigest(
  cursor: Reader | Writer,
  planHash: PlanHash,
  payload: Uint8Array,
): Uint8Array {
  if (!(planHash instanceof Uint8Array) || planHash.length !== 32) {
    cursor.fail("InvalidBytes", "expected a 32-byte plan hash");
  }
  const hash = createHasher();
  hash.update(DEBUG_DOMAIN);
  hash.update(planHash);
  hash.update(payload);
  return hash.digest();
}

function writeDebug(
  writer: Writer,
  debug: DebugFrame,
  planHash: PlanHash,
): Uint8Array {
  writer.tag(1);
  const start = writer.position;
  debugFrame.write(writer, debug);
  const debugHash = debugDigest(writer, planHash, writer.view(start));
  digest.write(writer, debugHash);
  return debugHash;
}

function readDebug(reader: Reader, planHash: PlanHash): DebugFrame {
  const start = reader.position;
  const debug = debugFrame.read(reader);
  const encoded = reader.view(start);
  const declared = digest.read(reader);
  if (compareBytes(declared, debugDigest(reader, planHash, encoded)) !== 0) {
    reader.fail("InvalidDebugHash");
  }
  return debug;
}
