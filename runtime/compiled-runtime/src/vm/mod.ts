export {
  ByteReader,
  ByteWriter,
  CANONICAL_NAN_BITS,
  canonicalizeF64,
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
  type ProjectedTuple,
  type ProjectionDescriptor,
  ProjectionLayoutCache,
  PUBLIC_CONF,
  readBinaryTupleSlot,
  readCapPayload,
  writeCapPayload,
} from "./tuple-codec.ts";

export {
  encodeSsaFunction,
  getCompiledRuntimeWasmPath,
  loadCompiledRuntimeWasmModule,
  type VerifyResult,
  type VmDeletedKey,
  type VmExecutionInput,
  type VmExecutionOutput,
  type VmLatticeConfig,
  type VmSidecarValue,
  WasmCoreEngine,
  WasmLtHashAccumulator,
} from "./wasm-vm.ts";

export {
  deriveSeededRandReference,
  executeSsaFunctionReference,
  ReferenceInterpreter,
  verifySsaFunctionReference,
} from "./reference-interpreter.ts";
