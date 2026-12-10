/**
 * Canonical pure-TypeScript ground-truth verifier and SSA interpreter used for
 * differential verification against the safe-Rust WASM core engine.
 */

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";

import type {
  CapabilityRef,
  ConfClassId,
  IntegRecordId,
  RelationId,
  ScalarValue,
  SlotId,
  SsaInstruction,
  SsaValueType,
  StagedOutboxIntent,
  StoredTuple,
  TupleSlotMeta,
  TypedSsaFunction,
} from "../types.ts";

import {
  ByteWriter,
  canonicalizeF64,
  EMPTY_INTEG,
  encodeBinaryTuple,
  isCapabilityRef,
  isDecimal128Value,
  PUBLIC_CONF,
} from "./tuple-codec.ts";
import type {
  ExecuteFunctionInput,
  VerifyResult,
  VmDeletedKey,
  VmExecutionInput,
  VmExecutionOutput,
  VmLatticeConfig,
  VmRelationKeyScanEntry,
  VmSidecarValue,
} from "./wasm-vm.ts";

export type { ExecuteFunctionInput };

const MAX_ALLOWED_FUEL = 50_000;
const MAX_TUPLE_RESOLUTION_ITERATIONS = 128;
const MAX_VM_STRING_BYTES = 262_144;
const TEXT_ENCODER = new TextEncoder();

const REG_CONST_UNSET = 0;
const REG_CONST_FALSE = 1;
const REG_CONST_BOOL = 2;
const REG_DYNAMIC = 3;

function utf8ByteLength(text: string): number {
  return TEXT_ENCODER.encode(text).byteLength;
}

function recordRegConstFlagReference(
  flags: Uint8Array,
  regIdx: number,
  inst: SsaInstruction,
): void {
  if (inst.op === "const_bool") {
    const thisFlag = inst.value ? REG_CONST_BOOL : REG_CONST_FALSE;
    const prev = flags[regIdx];
    flags[regIdx] = prev === REG_CONST_UNSET
      ? thisFlag
      : prev === thisFlag
      ? prev
      : prev === REG_CONST_FALSE || prev === REG_CONST_BOOL
      ? REG_CONST_BOOL
      : REG_DYNAMIC;
  } else {
    flags[regIdx] = REG_DYNAMIC;
  }
}

type PcPopUnwindReference =
  | { readonly kind: "none" }
  | { readonly kind: "ret" }
  | { readonly kind: "jump"; readonly targetPc: number };

function classifyPcPopUnwindReference(
  instructions: readonly SsaInstruction[],
  pc: number,
  regConstFlags: Uint8Array,
): PcPopUnwindReference {
  let idx = pc + 1;
  while (idx < instructions.length) {
    const inst = instructions[idx];
    if (inst.op === "pc_pop") {
      idx += 1;
      continue;
    }
    if (inst.op === "ret") {
      return { kind: "ret" };
    }
    if (inst.op === "const_bool" && !inst.value) {
      const next = instructions[idx + 1];
      if (
        next !== undefined &&
        next.op === "branch_if_not" &&
        next.condReg === inst.dst &&
        regConstFlags[next.condReg] === REG_CONST_FALSE
      ) {
        return { kind: "jump", targetPc: next.targetPc };
      }
      return { kind: "none" };
    }
    return { kind: "none" };
  }
  return { kind: "none" };
}

interface InstSpec {
  readonly dst?: readonly [number, SsaValueType];
  readonly srcs: readonly (readonly [number, SsaValueType | undefined])[];
}

/** Validates `func` using the canonical TypeScript reference `PlanVerifier`. */
export function verifySsaFunctionReference(
  func: TypedSsaFunction,
): VerifyResult {
  if (func.registerCount <= 0 || func.registerCount > 65_535) {
    return {
      ok: false,
      code: "InvalidRegisterCount",
      message: "registerCount must be in 1..=65535",
    };
  }
  if (func.maxFuel <= 0 || func.maxFuel > MAX_ALLOWED_FUEL) {
    return {
      ok: false,
      code: "InvalidMaxFuel",
      message: "maxFuel must be in 1..=50000",
    };
  }
  if (func.instructions.length === 0) {
    return {
      ok: false,
      code: "EmptyFunction",
      message: "TypedSsaFunction must contain at least one instruction",
    };
  }
  const lastInst = func.instructions[func.instructions.length - 1];
  if (lastInst.op !== "ret") {
    return {
      ok: false,
      code: "MissingTerminalRet",
      message: "TypedSsaFunction must end with a ret instruction",
    };
  }

  const n = func.instructions.length;
  const regCount = func.registerCount;
  if (n > 8192 || regCount > 4096 || n * regCount > 2_000_000) {
    return {
      ok: false,
      code: "FunctionComplexityExceeded",
      message:
        "function exceeds verifier instruction or register complexity bounds",
    };
  }
  const regTypes: (SsaValueType | undefined)[] = new Array(regCount);
  const regConstFlags = new Uint8Array(regCount);
  const readRels = new Set(func.declaredReadRelations);
  const writeRels = new Set(func.declaredWriteRelations);

  const checkBound = (reg: number): VerifyResult | undefined => {
    if (!Number.isInteger(reg) || reg < 0 || reg >= regCount) {
      return {
        ok: false,
        code: "RegisterOutOfBounds",
        message: "register index >= registerCount",
      };
    }
    return undefined;
  };

  const setRegType = (
    reg: number,
    ty: SsaValueType,
  ): VerifyResult | undefined => {
    const existing = regTypes[reg];
    if (existing === undefined) {
      regTypes[reg] = ty;
      return undefined;
    }
    if (existing === ty) {
      return undefined;
    }
    return {
      ok: false,
      code: isCapType(ty) || isCapType(existing)
        ? "CapabilityForgery"
        : "TypeMismatch",
      message: "register redefined with conflicting type",
    };
  };

  for (let pc = 0; pc < func.instructions.length; pc++) {
    const inst = func.instructions[pc];
    const spec = getInstSpec(inst);
    for (const [srcReg] of spec.srcs) {
      const boundErr = checkBound(srcReg);
      if (boundErr !== undefined) {
        return boundErr;
      }
    }
    if (spec.dst !== undefined) {
      const boundErr = checkBound(spec.dst[0]);
      if (boundErr !== undefined) {
        return boundErr;
      }
      const typeErr = setRegType(spec.dst[0], spec.dst[1]);
      if (typeErr !== undefined) {
        return typeErr;
      }
      recordRegConstFlagReference(regConstFlags, spec.dst[0], inst);
    }

    if (inst.op === "load_arg") {
      if (inst.argIndex < 0 || inst.argIndex >= func.paramTypes.length) {
        return {
          ok: false,
          code: "ArgIndexOutOfBounds",
          message: "argIndex out of bounds",
        };
      }
      if (func.paramTypes[inst.argIndex] !== inst.expectedType) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "load_arg expectedType does not match paramTypes",
        };
      }
    } else if (inst.op === "arg_is_null") {
      if (
        !Number.isInteger(inst.argIndex) ||
        inst.argIndex < 0 ||
        inst.argIndex >= func.paramTypes.length
      ) {
        return {
          ok: false,
          code: "ArgIndexOutOfBounds",
          message: "argIndex out of bounds",
        };
      }
    } else if (
      inst.op === "regex_extract" ||
      inst.op === "regex_extract_all" ||
      inst.op === "regex_match"
    ) {
      try {
        compileRegexReference(inst.pattern);
      } catch (err) {
        return {
          ok: false,
          code: "InvalidRegex",
          message: err instanceof Error ? err.message : String(err),
        };
      }
    } else if (inst.op === "str_split_count" || inst.op === "str_split_at") {
      if (inst.sep.length === 0) {
        return {
          ok: false,
          code: "InvalidSeparator",
          message: "split separator must not be empty",
        };
      }
    } else if (inst.op === "cap_narrow") {
      if (inst.targetRight !== "compare" && inst.targetRight !== "read") {
        return {
          ok: false,
          code: "CapabilityWidening",
          message: "cap_narrow targetRight must be compare or read",
        };
      }
    } else if (inst.op === "stage_outbox" || inst.op === "mint_cap") {
      if (func.role === "kernel") {
        return {
          ok: false,
          code: "KernelMutationForbidden",
          message: "kernel cannot execute mutation instructions",
        };
      }
    } else if (
      inst.op === "read_tuple" ||
      inst.op === "tuple_exists" ||
      inst.op === "tuple_author_did"
    ) {
      if (!readRels.has(inst.relationId)) {
        return {
          ok: false,
          code: "UndeclaredRelationRead",
          message: "relation not in declaredReadRelations",
        };
      }
    } else if (inst.op === "relation_keys") {
      if (func.role !== "handler") {
        return {
          ok: false,
          code: "KernelMutationForbidden",
          message: "relation_keys is only allowed in handler functions",
        };
      }
      if (!readRels.has(inst.relationId)) {
        return {
          ok: false,
          code: "UndeclaredRelationRead",
          message: "relation not in declaredReadRelations",
        };
      }
      if (
        !Number.isInteger(inst.limit) ||
        inst.limit < 0 ||
        inst.limit > 10_000
      ) {
        return {
          ok: false,
          code: "InvalidScanLimit",
          message: "relation_keys limit must be <= 10000",
        };
      }
    } else if (inst.op === "make_tuple") {
      for (const sv of inst.slotValues) {
        const boundErr = checkBound(sv.reg);
        if (boundErr !== undefined) {
          return boundErr;
        }
      }
    } else if (inst.op === "write_tuple") {
      if (func.role === "kernel") {
        return {
          ok: false,
          code: "KernelMutationForbidden",
          message: "kernel cannot execute mutation instructions",
        };
      }
      if (!writeRels.has(inst.relationId)) {
        return {
          ok: false,
          code: "UndeclaredRelationWrite",
          message: "relation not in declaredWriteRelations",
        };
      }
      for (const sv of inst.slotValues) {
        const boundErr = checkBound(sv.reg);
        if (boundErr !== undefined) {
          return boundErr;
        }
      }
    } else if (inst.op === "delete_tuple") {
      if (func.role === "kernel") {
        return {
          ok: false,
          code: "KernelMutationForbidden",
          message: "kernel cannot execute mutation instructions",
        };
      }
      if (!writeRels.has(inst.relationId)) {
        return {
          ok: false,
          code: "UndeclaredRelationWrite",
          message: "relation not in declaredWriteRelations",
        };
      }
    } else if (inst.op === "select") {
      const tt = regTypes[inst.whenTrueReg];
      const ft = regTypes[inst.whenFalseReg];
      if (tt === undefined || ft === undefined) {
        return {
          ok: false,
          code: "UninitializedRegister",
          message: "select branch register type unknown",
        };
      }
      if (tt !== ft) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "select branch types mismatch",
        };
      }
      const dstErr = setRegType(inst.dst, tt);
      if (dstErr !== undefined) {
        return dstErr;
      }
      regConstFlags[inst.dst] = REG_DYNAMIC;
    } else if (inst.op === "branch_if_not") {
      if (
        !Number.isInteger(inst.targetPc) ||
        inst.targetPc < 0 ||
        inst.targetPc >= func.instructions.length ||
        inst.targetPc === pc
      ) {
        return {
          ok: false,
          code: "InvalidBranchTarget",
          message: "branch_if_not targetPc out of bounds",
        };
      }
    }
  }

  const visitedDepth: (number | undefined)[] = new Array(n);
  const visitedAssigned: (boolean[] | undefined)[] = new Array(n);
  const queue: number[] = [0];
  visitedDepth[0] = 0;
  visitedAssigned[0] = new Array(regCount).fill(false);

  while (queue.length > 0) {
    const pc = queue.pop()!;
    let depth = visitedDepth[pc]!;
    const assigned = visitedAssigned[pc]!.slice();
    const inst = func.instructions[pc];
    const spec = getInstSpec(inst);

    for (const [srcReg, expectedTy] of spec.srcs) {
      if (!assigned[srcReg]) {
        return {
          ok: false,
          code: "UninitializedRegister",
          message: "register read before assignment",
        };
      }
      const actual = regTypes[srcReg];
      if (actual === undefined) {
        return {
          ok: false,
          code: "UninitializedRegister",
          message: "register has no static type",
        };
      }
      if (expectedTy !== undefined && actual !== expectedTy) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "register type mismatch",
        };
      }
    }

    const nextPcs: number[] = [];
    if (inst.op === "eq") {
      const lt = regTypes[inst.lhs]!;
      const rt = regTypes[inst.rhs]!;
      if (
        isCapType(lt) ||
        isCapType(rt) ||
        lt === "tuple" ||
        rt === "tuple" ||
        lt !== rt
      ) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "eq operand types invalid or mismatched",
        };
      }
      nextPcs.push(pc + 1);
    } else if (inst.op === "cap_eq") {
      if (!isCapType(regTypes[inst.lhs]!) || !isCapType(regTypes[inst.rhs]!)) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "cap_eq requires capability operands",
        };
      }
      nextPcs.push(pc + 1);
    } else if (inst.op === "cap_narrow") {
      const srcTy = regTypes[inst.src]!;
      if (!isCapType(srcTy)) {
        return {
          ok: false,
          code: "CapabilityForgery",
          message: "cap_narrow src register is not a capability",
        };
      }
      if (!capAllowsNarrow(srcTy, inst.targetRight)) {
        return {
          ok: false,
          code: "CapabilityWidening",
          message: "cap_narrow cannot widen capability right",
        };
      }
      nextPcs.push(pc + 1);
    } else if (
      inst.op === "cap_handle_id" || inst.op === "cap_target_space"
    ) {
      if (!isCapType(regTypes[inst.src]!)) {
        return {
          ok: false,
          code: "CapabilityForgery",
          message: "cap accessor src register is not a capability",
        };
      }
      nextPcs.push(pc + 1);
    } else if (inst.op === "write_tuple" || inst.op === "make_tuple") {
      for (const sv of inst.slotValues) {
        if (!assigned[sv.reg] || regTypes[sv.reg] === undefined) {
          return {
            ok: false,
            code: "UninitializedRegister",
            message: "register read before assignment",
          };
        }
        if (regTypes[sv.reg] === "tuple") {
          return {
            ok: false,
            code: "TypeMismatch",
            message: "tuple slot cannot hold a nested tuple",
          };
        }
      }
      nextPcs.push(pc + 1);
    } else if (inst.op === "pc_push") {
      depth += 1;
      nextPcs.push(pc + 1);
    } else if (inst.op === "pc_pop") {
      if (depth === 0) {
        return {
          ok: false,
          code: "UnbalancedPcStack",
          message: "pc_pop with empty pc stack",
        };
      }
      depth -= 1;
      nextPcs.push(pc + 1);
    } else if (inst.op === "select") {
      if (regTypes[inst.whenTrueReg] !== regTypes[inst.whenFalseReg]) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "select branch types mismatch",
        };
      }
      assigned[inst.dst] = true;
      nextPcs.push(pc + 1);
    } else if (inst.op === "branch_if_not") {
      nextPcs.push(pc + 1, inst.targetPc);
    } else if (inst.op === "ret") {
      if (depth !== 0) {
        return {
          ok: false,
          code: "UnbalancedPcStack",
          message: "ret reached with non-zero pc_push depth",
        };
      }
      if (regTypes[inst.src] !== func.returnType) {
        return {
          ok: false,
          code: "TypeMismatch",
          message: "ret register type does not match returnType",
        };
      }
    } else {
      nextPcs.push(pc + 1);
    }

    if (spec.dst !== undefined) {
      assigned[spec.dst[0]] = true;
    }

    for (const succ of nextPcs) {
      if (succ >= n) {
        return {
          ok: false,
          code: "FallthroughPastEnd",
          message: "instruction falls off end without ret",
        };
      }
      if (visitedDepth[succ] === undefined) {
        visitedDepth[succ] = depth;
        visitedAssigned[succ] = assigned.slice();
        queue.push(succ);
      } else {
        if (visitedDepth[succ] !== depth) {
          return {
            ok: false,
            code: "UnbalancedPcStack",
            message: "conflicting pc_push depths at control-flow join",
          };
        }
        const prevAssigned = visitedAssigned[succ]!;
        let changed = false;
        for (let r = 0; r < regCount; r++) {
          const merged = prevAssigned[r] && assigned[r];
          if (prevAssigned[r] !== merged) {
            prevAssigned[r] = merged;
            changed = true;
          }
        }
        if (changed) {
          queue.push(succ);
        }
      }
    }
  }

  const activeBranches: {
    readonly depth: number;
    readonly branchPc: number;
    readonly targetPc: number;
  }[] = [];
  for (let pc = 0; pc < n; pc++) {
    const d = visitedDepth[pc];
    if (d === undefined) {
      continue;
    }
    for (let i = activeBranches.length - 1; i >= 0; i--) {
      if (activeBranches[i].targetPc <= pc) {
        activeBranches.splice(i, 1);
      }
    }
    const inst = func.instructions[pc];
    if (inst.op === "branch_if_not") {
      const flag = regConstFlags[inst.condReg];
      const isConstBool = flag === REG_CONST_FALSE || flag === REG_CONST_BOOL;
      if (inst.targetPc > pc && !isConstBool) {
        if (d === 0) {
          return {
            ok: false,
            code: "UnprotectedBranch",
            message:
              "forward conditional branch_if_not requires active pc_push",
          };
        }
        activeBranches.push({
          depth: d,
          branchPc: pc,
          targetPc: inst.targetPc,
        });
      }
    } else if (inst.op === "pc_pop") {
      const unwind = classifyPcPopUnwindReference(
        func.instructions,
        pc,
        regConstFlags,
      );
      for (const br of activeBranches) {
        if (d <= br.depth) {
          const allowed = unwind.kind === "ret" ||
            (unwind.kind === "jump" &&
              (unwind.targetPc <= br.branchPc ||
                unwind.targetPc >= br.targetPc));
          if (!allowed) {
            return {
              ok: false,
              code: "UnprotectedBranch",
              message:
                "pc_pop exits pc_push region before branch_if_not targetPc",
            };
          }
        }
      }
    }
  }

  return { ok: true };
}

/**
 * Executes `input` deterministically using the pure-TypeScript canonical
 * reference interpreter, enforcing fuel metering, CFC sidecar joins,
 * `pc_push`/`pc_pop` noninterference, on-demand `tupleResolver` suspension,
 * and atomic `TxOverlay` rollback.
 */
export function executeSsaFunctionReference(
  input: VmExecutionInput,
): VmExecutionOutput {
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

  for (let iter = 0; iter <= MAX_TUPLE_RESOLUTION_ITERATIONS; iter++) {
    const outcome = executeSsaFunctionOnceReference(
      {
        ...input,
        baseTuples: workingBaseTuples,
        knownMissingKeys: workingKnownMissing,
        relationKeyScans: workingRelationKeyScans,
      },
      onDemandReads,
    );
    if (outcome.kind === "done") {
      return outcome.output;
    }
    if (outcome.kind === "needs_tuple") {
      if (!onDemandReads || input.tupleResolver === undefined) {
        return makeFaultOutput(
          input,
          "NeedsTuple",
          `missing tuple (${outcome.relationId}, ${outcome.primaryKey})`,
          outcome.fuelUsed,
        );
      }
      if (iter === MAX_TUPLE_RESOLUTION_ITERATIONS) {
        return makeFaultOutput(
          input,
          "TupleResolutionLimitExceeded",
          "exceeded 128 on-demand tuple resolution iterations",
          outcome.fuelUsed,
        );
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
      return makeFaultOutput(
        input,
        "TupleResolutionLimitExceeded",
        "exceeded 128 on-demand tuple resolution iterations",
        outcome.fuelUsed,
      );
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

  return makeFaultOutput(
    input,
    "TupleResolutionLimitExceeded",
    "exceeded 128 on-demand tuple resolution iterations",
    0,
  );
}

type ReferenceStepOutcome =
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

function executeSsaFunctionOnceReference(
  input: VmExecutionInput,
  onDemandReads: boolean,
): ReferenceStepOutcome {
  const verifyRes = verifySsaFunctionReference(input.func);
  if (!verifyRes.ok) {
    return {
      kind: "done",
      output: makeFaultOutput(input, verifyRes.code, verifyRes.message, 0),
    };
  }
  if (input.args.length !== input.func.paramTypes.length) {
    return {
      kind: "done",
      output: makeFaultOutput(
        input,
        "TypeMismatch",
        "argument count mismatch",
        0,
      ),
    };
  }

  const lattice = new ReferenceLattice(input.lattice);
  const regs: (VmSidecarValue | undefined)[] = new Array(
    input.func.registerCount,
  );
  const pcStack: (readonly [ConfClassId, IntegRecordId])[] = [];
  let exitTaintConf: ConfClassId = PUBLIC_CONF;
  const taintExitConf = (conf: ConfClassId): void => {
    exitTaintConf = lattice.joinConf(exitTaintConf, conf);
  };
  const overlay = new Map<
    string,
    { readonly kind: "written"; readonly tuple: StoredTuple } | {
      readonly kind: "deleted";
      readonly relationId: number;
      readonly primaryKey: string;
      readonly confId: ConfClassId;
      readonly integId: IntegRecordId;
    }
  >();
  const baseMap = new Map<string, StoredTuple>();
  for (const t of input.baseTuples ?? []) {
    baseMap.set(tupleMapKey(t.relationId, t.primaryKey), t);
  }
  const knownMissingSet = new Set<string>();
  for (const km of input.knownMissingKeys ?? []) {
    knownMissingSet.add(tupleMapKey(km.relationId, km.primaryKey));
  }

  const stagedOutbox: StagedOutboxIntent[] = [];

  const commitSeq = input.commitSeq ?? 1;
  let randCounter = 0n;
  let mintCounter = 0n;
  let opIdxCounter = 0;
  let fuelRemaining = input.func.maxFuel;
  let fuelUsed = 0;
  let pc = 0;

  const chargeExtraFuel = (extraFuel: number): void => {
    if (extraFuel > fuelRemaining) {
      fuelUsed = input.func.maxFuel;
      fuelRemaining = 0;
      throw new VmFaultError("FuelExhausted", "instruction fuel exhausted");
    }
    fuelRemaining -= extraFuel;
    fuelUsed += extraFuel;
  };

  const safeCurrentPcConf = (): ConfClassId => {
    try {
      return currentPcLabel(pcStack, exitTaintConf, lattice).pcConf;
    } catch {
      return exitTaintConf;
    }
  };

  while (true) {
    if (fuelRemaining === 0) {
      return {
        kind: "done",
        output: makeFaultOutput(
          input,
          "FuelExhausted",
          "instruction fuel exhausted",
          fuelUsed,
          safeCurrentPcConf(),
        ),
      };
    }
    fuelRemaining -= 1;
    fuelUsed += 1;

    const inst = input.func.instructions[pc];
    if (inst === undefined) {
      return {
        kind: "done",
        output: makeFaultOutput(
          input,
          "InvalidPc",
          "pc out of bounds",
          fuelUsed,
        ),
      };
    }

    try {
      const { pcConf, pcInteg } = currentPcLabel(
        pcStack,
        exitTaintConf,
        lattice,
      );
      const applyPcConf = (c: ConfClassId): ConfClassId =>
        lattice.joinConf(pcConf, c);
      const applyPcInteg = (i: IntegRecordId): IntegRecordId =>
        pcInteg !== undefined ? lattice.meetInteg(i, pcInteg) : i;

      switch (inst.op) {
        case "const_null":
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: null,
          };
          pc += 1;
          break;
        case "const_bool":
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: inst.value,
          };
          pc += 1;
          break;
        case "const_i64":
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: BigInt.asIntN(64, inst.value),
          };
          pc += 1;
          break;
        case "const_f64":
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: canonicalizeF64(inst.value),
          };
          pc += 1;
          break;
        case "const_utf8":
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: inst.value,
          };
          pc += 1;
          break;
        case "load_arg": {
          const arg = input.args[inst.argIndex];
          if (!runtimeValueMatchesType(arg.value, inst.expectedType)) {
            throw new VmFaultError(
              "TypeMismatch",
              "runtime argument does not match expectedType",
            );
          }
          regs[inst.dst] = {
            confId: applyPcConf(arg.confId),
            integId: applyPcInteg(arg.integId),
            value: arg.value,
          };
          pc += 1;
          break;
        }
        case "add_i64":
        case "sub_i64":
        case "mul_i64":
        case "div_i64":
        case "rem_i64": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lv = asBigInt64(l.value);
          const rv = asBigInt64(r.value);
          let out: bigint;
          if (inst.op === "add_i64") {
            out = BigInt.asIntN(64, lv + rv);
          } else if (inst.op === "sub_i64") {
            out = BigInt.asIntN(64, lv - rv);
          } else if (inst.op === "mul_i64") {
            out = BigInt.asIntN(64, lv * rv);
          } else if (inst.op === "div_i64") {
            if (rv === 0n) {
              throw new VmFaultError(
                "DivisionByZero",
                "integer division by zero",
              );
            }
            out = BigInt.asIntN(64, lv / rv);
          } else {
            if (rv === 0n) {
              throw new VmFaultError("DivisionByZero", "rem_i64 by zero");
            }
            out = BigInt.asIntN(64, lv % rv);
          }
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: out,
          };
          pc += 1;
          break;
        }
        case "add_f64":
        case "sub_f64":
        case "mul_f64":
        case "div_f64": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lv = canonicalizeF64(asNumber(l.value));
          const rv = canonicalizeF64(asNumber(r.value));
          let raw: number;
          if (inst.op === "add_f64") {
            raw = lv + rv;
          } else if (inst.op === "sub_f64") {
            raw = lv - rv;
          } else if (inst.op === "mul_f64") {
            raw = lv * rv;
          } else {
            raw = lv / rv;
          }
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: canonicalizeF64(raw),
          };
          pc += 1;
          break;
        }
        case "eq": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: scalarEq(l.value, r.value),
          };
          pc += 1;
          break;
        }
        case "lt_i64":
        case "le_i64": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lv = asBigInt64(l.value);
          const rv = asBigInt64(r.value);
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: inst.op === "lt_i64" ? lv < rv : lv <= rv,
          };
          pc += 1;
          break;
        }
        case "lt_f64":
        case "le_f64": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lv = canonicalizeF64(asNumber(l.value));
          const rv = canonicalizeF64(asNumber(r.value));
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: inst.op === "lt_f64" ? lv < rv : lv <= rv,
          };
          pc += 1;
          break;
        }
        case "and_bool":
        case "or_bool": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lv = asBoolean(l.value);
          const rv = asBoolean(r.value);
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(l.confId, r.confId)),
            integId: applyPcInteg(lattice.meetInteg(l.integId, r.integId)),
            value: inst.op === "and_bool" ? lv && rv : lv || rv,
          };
          pc += 1;
          break;
        }
        case "not_bool": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: !asBoolean(s.value),
          };
          pc += 1;
          break;
        }
        case "str_concat": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lt = asString(l.value);
          const rt = asString(r.value);
          const outBytes = utf8ByteLength(lt) + utf8ByteLength(rt);
          if (outBytes > MAX_VM_STRING_BYTES) {
            throw new VmFaultError(
              "StringLengthExceeded",
              "string exceeds 262144-byte VM limit",
            );
          }
          const jc = lattice.joinConf(l.confId, r.confId);
          const ji = lattice.meetInteg(l.integId, r.integId);
          chargeExtraFuel(Math.floor(outBytes / 1024));
          regs[inst.dst] = {
            confId: applyPcConf(jc),
            integId: applyPcInteg(ji),
            value: lt + rt,
          };
          pc += 1;
          break;
        }
        case "str_len_utf16": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: BigInt(asString(s.value).length),
          };
          pc += 1;
          break;
        }
        case "str_slice_utf16": {
          const s = requireReg(regs, inst.src);
          const st = requireReg(regs, inst.start);
          const en = requireReg(regs, inst.end);
          const text = asString(s.value);
          const startIdx = asBigInt64(st.value);
          const endIdx = asBigInt64(en.value);
          const len = BigInt(text.length);
          const sPos = startIdx < 0n
            ? 0
            : Number(startIdx > len ? len : startIdx);
          const ePos = endIdx < 0n ? 0 : Number(endIdx > len ? len : endIdx);
          const sliced = ePos <= sPos
            ? ""
            : text.slice(sPos, ePos).toWellFormed();
          const c1 = lattice.joinConf(s.confId, st.confId);
          const c2 = lattice.joinConf(c1, en.confId);
          const i1 = lattice.meetInteg(s.integId, st.integId);
          const i2 = lattice.meetInteg(i1, en.integId);
          regs[inst.dst] = {
            confId: applyPcConf(c2),
            integId: applyPcInteg(i2),
            value: sliced,
          };
          pc += 1;
          break;
        }
        case "regex_extract":
        case "regex_extract_all":
        case "regex_match": {
          const s = requireReg(regs, inst.src);
          const text = asString(s.value).toWellFormed();
          chargeExtraFuel(Math.floor(utf8ByteLength(text) / 1024));
          const prog = compileRegexReference(inst.pattern);
          const matched = inst.op === "regex_extract"
            ? regexExtractNfaReference(prog, text)
            : inst.op === "regex_extract_all"
            ? regexExtractAllNfaReference(prog, text)
            : regexMatchNfaReference(prog, text);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: matched,
          };
          pc += 1;
          break;
        }
        case "cap_eq": {
          const l = requireReg(regs, inst.lhs);
          const r = requireReg(regs, inst.rhs);
          const lc = asCapability(l.value);
          const rc = asCapability(r.value);
          const eq = lc.handleId === rc.handleId &&
            lc.targetSpaceDid === rc.targetSpaceDid &&
            lc.grantId === rc.grantId;
          const conf = applyPcConf(
            lattice.joinConf(
              lattice.joinConf(l.confId, r.confId),
              lattice.joinConf(lc.linkConfId, rc.linkConfId),
            ),
          );
          const integ = applyPcInteg(
            lattice.meetInteg(
              lattice.meetInteg(l.integId, r.integId),
              lattice.meetInteg(lc.linkIntegId, rc.linkIntegId),
            ),
          );
          regs[inst.dst] = { confId: conf, integId: integ, value: eq };
          pc += 1;
          break;
        }
        case "cap_narrow": {
          const s = requireReg(regs, inst.src);
          const cap = asCapability(s.value);
          if (!capRightAllowsNarrow(cap.right, inst.targetRight)) {
            throw new VmFaultError(
              "CapabilityViolation",
              "cannot widen capability right",
            );
          }
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: { ...cap, right: inst.targetRight },
          };
          pc += 1;
          break;
        }
        case "seeded_rand_u64": {
          const val = deriveSeededRandReference(
            input.eventId,
            inst.domainTag,
            randCounter,
          );
          randCounter += 1n;
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: applyPcInteg(EMPTY_INTEG),
            value: val,
          };
          pc += 1;
          break;
        }
        case "tuple_get": {
          const tr = requireReg(regs, inst.tupleReg);
          const tuple = asTuple(tr.value);
          if (inst.slotId < 0 || inst.slotId >= tuple.slots.length) {
            throw new VmFaultError("TypeMismatch", "slotId out of bounds");
          }
          const slotMeta = tuple.slots[inst.slotId];
          const slotVal = tuple.values[inst.slotId];
          if (!runtimeValueMatchesType(slotVal, inst.expectedType)) {
            throw new VmFaultError(
              "CapabilityViolation",
              "slot runtime value does not satisfy expectedType",
            );
          }
          const conf = applyPcConf(
            lattice.joinConf(
              lattice.joinConf(tr.confId, slotMeta.confId),
              tuple.header.linkCarriedConfId,
            ),
          );
          const integ = applyPcInteg(
            lattice.meetInteg(tr.integId, slotMeta.integId),
          );
          regs[inst.dst] = { confId: conf, integId: integ, value: slotVal };
          pc += 1;
          break;
        }
        case "tuple_slot_is_null": {
          const tr = requireReg(regs, inst.tupleReg);
          const tuple = asTuple(tr.value);
          if (inst.slotId < 0 || inst.slotId >= tuple.slots.length) {
            throw new VmFaultError("TypeMismatch", "slotId out of bounds");
          }
          const slotMeta = tuple.slots[inst.slotId];
          const slotVal = tuple.values[inst.slotId];
          const conf = applyPcConf(
            lattice.joinConf(
              lattice.joinConf(tr.confId, slotMeta.confId),
              tuple.header.linkCarriedConfId,
            ),
          );
          const integ = applyPcInteg(
            lattice.meetInteg(tr.integId, slotMeta.integId),
          );
          regs[inst.dst] = {
            confId: conf,
            integId: integ,
            value: slotVal === null,
          };
          pc += 1;
          break;
        }
        case "read_tuple": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const mapKey = tupleMapKey(inst.relationId, pk);
          const ov = overlay.get(mapKey);
          let tuple: StoredTuple | undefined;
          if (ov !== undefined) {
            if (ov.kind === "deleted") {
              throw new VmFaultError(
                "TupleNotFound",
                "tuple was deleted in turn",
              );
            }
            tuple = ov.tuple;
          } else {
            tuple = baseMap.get(mapKey);
            if (
              tuple === undefined && onDemandReads &&
              !knownMissingSet.has(mapKey)
            ) {
              return {
                kind: "needs_tuple",
                fuelUsed,
                relationId: inst.relationId,
                primaryKey: pk,
              };
            }
          }
          if (tuple === undefined) {
            throw new VmFaultError("TupleNotFound", "tuple not found");
          }
          regs[inst.dst] = {
            confId: applyPcConf(
              lattice.joinConf(kr.confId, tuple.header.derivedConfId),
            ),
            integId: applyPcInteg(
              lattice.meetInteg(kr.integId, tuple.header.derivedIntegId),
            ),
            value: tuple,
          };
          pc += 1;
          break;
        }
        case "tuple_exists": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const mapKey = tupleMapKey(inst.relationId, pk);
          const ov = overlay.get(mapKey);
          let foundTuple: StoredTuple | undefined;
          if (ov !== undefined) {
            if (ov.kind === "written") {
              foundTuple = ov.tuple;
            }
          } else {
            foundTuple = baseMap.get(mapKey);
            if (
              foundTuple === undefined && onDemandReads &&
              !knownMissingSet.has(mapKey)
            ) {
              return {
                kind: "needs_tuple",
                fuelUsed,
                relationId: inst.relationId,
                primaryKey: pk,
              };
            }
          }
          if (foundTuple !== undefined) {
            regs[inst.dst] = {
              confId: applyPcConf(
                lattice.joinConf(kr.confId, foundTuple.header.shapeConfId),
              ),
              integId: applyPcInteg(
                lattice.meetInteg(kr.integId, foundTuple.header.derivedIntegId),
              ),
              value: true,
            };
          } else {
            regs[inst.dst] = {
              confId: applyPcConf(kr.confId),
              integId: applyPcInteg(kr.integId),
              value: false,
            };
          }
          pc += 1;
          break;
        }
        case "make_tuple": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const existenceConf = applyPcConf(kr.confId);
          const tuple = buildTupleFromSlotWritesReference({
            relationId: inst.relationId,
            primaryKey: pk,
            existing: undefined,
            slotValues: inst.slotValues,
            declaredConfId: undefined,
            opIdx: 0,
            commitSeq,
            existenceConf,
            regs,
            lattice,
            applyPcConf,
            applyPcInteg,
          });
          regs[inst.dst] = {
            confId: tuple.header.derivedConfId,
            integId: tuple.header.derivedIntegId,
            value: tuple,
          };
          pc += 1;
          break;
        }
        case "write_tuple": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const existenceConf = applyPcConf(kr.confId);
          if (!lattice.canFlowConf(existenceConf, inst.targetMaxConfId)) {
            throw new VmFaultError(
              "ConfidentialControlFlowLeak",
              "write_tuple confidentiality cannot flow to targetMaxConfId",
            );
          }
          const mapKey = tupleMapKey(inst.relationId, pk);
          const ov = overlay.get(mapKey);
          const existing = ov !== undefined
            ? (ov.kind === "written" ? ov.tuple : undefined)
            : baseMap.get(mapKey);
          const tuple = buildTupleFromSlotWritesReference({
            relationId: inst.relationId,
            primaryKey: pk,
            existing,
            slotValues: inst.slotValues,
            declaredConfId: inst.targetMaxConfId,
            opIdx: opIdxCounter,
            commitSeq,
            existenceConf,
            regs,
            lattice,
            applyPcConf,
            applyPcInteg,
          });
          opIdxCounter += 1;
          overlay.set(mapKey, { kind: "written", tuple });
          pc += 1;
          break;
        }
        case "delete_tuple": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const existenceConf = applyPcConf(kr.confId);
          const existenceInteg = applyPcInteg(kr.integId);
          if (!lattice.canFlowConf(existenceConf, inst.targetMaxConfId)) {
            throw new VmFaultError(
              "ConfidentialControlFlowLeak",
              "delete_tuple confidentiality cannot flow to targetMaxConfId",
            );
          }
          overlay.set(tupleMapKey(inst.relationId, pk), {
            kind: "deleted",
            relationId: inst.relationId,
            primaryKey: pk,
            confId: existenceConf,
            integId: existenceInteg,
          });
          pc += 1;
          break;
        }
        case "stage_outbox": {
          const dr = requireReg(regs, inst.destinationReg);
          const pr = requireReg(regs, inst.payloadReg);
          const ir = requireReg(regs, inst.idempotencyKeyReg);
          const dest = asString(dr.value);
          const payload = asString(pr.value);
          const idemp = asString(ir.value);
          const joinedConf = applyPcConf(
            lattice.joinConf(
              dr.confId,
              lattice.joinConf(pr.confId, ir.confId),
            ),
          );
          if (!lattice.canFlowConf(joinedConf, inst.targetMaxConfId)) {
            throw new VmFaultError(
              "ConfidentialControlFlowLeak",
              "stage_outbox confidentiality cannot flow to targetMaxConfId",
            );
          }
          const digest = `blake3:${
            bytesToHex(blake3(TEXT_ENCODER.encode(payload)))
          }`;
          stagedOutbox.push({
            outboxId: `outbox:${commitSeq}:${stagedOutbox.length}`,
            stagedAtSeq: commitSeq,
            sinkName: inst.sinkName,
            destination: dest,
            valueDigest: digest,
            payloadText: payload,
            idempotencyKey: idemp,
            payloadConfId: applyPcConf(pr.confId),
            payloadIntegId: applyPcInteg(pr.integId),
          });
          pc += 1;
          break;
        }
        case "pc_push": {
          const cr = requireReg(regs, inst.condReg);
          asBoolean(cr.value);
          pcStack.push([cr.confId, cr.integId]);
          pc += 1;
          break;
        }
        case "pc_pop": {
          if (pcStack.pop() === undefined) {
            throw new VmFaultError(
              "UnbalancedPcStack",
              "pc_pop on empty stack",
            );
          }
          pc += 1;
          break;
        }
        case "select": {
          const cr = requireReg(regs, inst.condReg);
          const cond = asBoolean(cr.value);
          const tr = requireReg(regs, inst.whenTrueReg);
          const fr = requireReg(regs, inst.whenFalseReg);
          const chosen = cond ? tr : fr;
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(cr.confId, chosen.confId)),
            integId: applyPcInteg(
              lattice.meetInteg(cr.integId, chosen.integId),
            ),
            value: chosen.value,
          };
          pc += 1;
          break;
        }
        case "branch_if_not": {
          const cr = requireReg(regs, inst.condReg);
          const cond = asBoolean(cr.value);
          if (!lattice.canFlowConf(cr.confId, pcConf)) {
            throw new VmFaultError(
              "UnprotectedSecretBranch",
              "branch_if_not on confidential condition requires pc_push",
            );
          }
          if (
            branchSpansExitReference(
              input.func.instructions,
              pc,
              inst.targetPc,
            )
          ) {
            taintExitConf(applyPcConf(cr.confId));
          }
          pc = cond ? pc + 1 : inst.targetPc;
          break;
        }
        case "arg_is_null": {
          if (inst.argIndex < 0 || inst.argIndex >= input.args.length) {
            throw new VmFaultError(
              "ArgIndexOutOfBounds",
              "argIndex out of bounds",
            );
          }
          const arg = input.args[inst.argIndex];
          regs[inst.dst] = {
            confId: applyPcConf(arg.confId),
            integId: applyPcInteg(arg.integId),
            value: arg.value === null,
          };
          pc += 1;
          break;
        }
        case "assert_true": {
          const cr = requireReg(regs, inst.condReg);
          const cond = asBoolean(cr.value);
          const effConf = applyPcConf(cr.confId);
          taintExitConf(effConf);
          if (!cond) {
            throw new VmFaultError(inst.errorCode, inst.message, effConf);
          }
          pc += 1;
          break;
        }
        case "str_trim": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: asString(s.value).trim(),
          };
          pc += 1;
          break;
        }
        case "str_to_lower": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: lowercaseUtf8Reference(asString(s.value)),
          };
          pc += 1;
          break;
        }
        case "i64_to_utf8": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: String(asBigInt64(s.value)),
          };
          pc += 1;
          break;
        }
        case "utf8_to_i64": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: parseI64DecReference(asString(s.value).trim()),
          };
          pc += 1;
          break;
        }
        case "str_split_count": {
          const s = requireReg(regs, inst.src);
          const text = asString(s.value);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: text.length === 0 ? 0n : BigInt(text.split(inst.sep).length),
          };
          pc += 1;
          break;
        }
        case "str_split_at": {
          const s = requireReg(regs, inst.src);
          const ir = requireReg(regs, inst.indexReg);
          const text = asString(s.value);
          const idx = asBigInt64(ir.value);
          let part = "";
          if (text.length > 0 && idx >= 0n) {
            const parts = text.split(inst.sep);
            if (idx < BigInt(parts.length)) {
              part = parts[Number(idx)];
            }
          }
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(s.confId, ir.confId)),
            integId: applyPcInteg(lattice.meetInteg(s.integId, ir.integId)),
            value: part,
          };
          pc += 1;
          break;
        }
        case "i64_to_f64": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: canonicalizeF64(Number(asBigInt64(s.value))),
          };
          pc += 1;
          break;
        }
        case "f64_to_i64": {
          const s = requireReg(regs, inst.src);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: f64ToI64SatReference(canonicalizeF64(asNumber(s.value))),
          };
          pc += 1;
          break;
        }
        case "str_grapheme_count": {
          const s = requireReg(regs, inst.src);
          const [count] = graphemeScanReference(asString(s.value), undefined);
          regs[inst.dst] = {
            confId: applyPcConf(s.confId),
            integId: applyPcInteg(s.integId),
            value: count,
          };
          pc += 1;
          break;
        }
        case "str_grapheme_at": {
          const s = requireReg(regs, inst.src);
          const ir = requireReg(regs, inst.indexReg);
          const text = asString(s.value);
          const idx = asBigInt64(ir.value);
          let cluster = "";
          if (
            text.length > 0 && idx >= 0n &&
            idx <= BigInt(Number.MAX_SAFE_INTEGER)
          ) {
            cluster = graphemeScanReference(text, Number(idx))[1];
          }
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(s.confId, ir.confId)),
            integId: applyPcInteg(lattice.meetInteg(s.integId, ir.integId)),
            value: cluster,
          };
          pc += 1;
          break;
        }
        case "str_codepoint_slice": {
          const s = requireReg(regs, inst.src);
          const st = requireReg(regs, inst.startReg);
          const en = requireReg(regs, inst.endReg);
          const chars = Array.from(asString(s.value).toWellFormed());
          const startIdx = asBigInt64(st.value);
          const endIdx = asBigInt64(en.value);
          const len = BigInt(chars.length);
          const sPos = startIdx < 0n
            ? 0
            : Number(startIdx > len ? len : startIdx);
          const ePos = endIdx < 0n ? 0 : Number(endIdx > len ? len : endIdx);
          const sliced = ePos <= sPos ? "" : chars.slice(sPos, ePos).join("");
          const c1 = lattice.joinConf(s.confId, st.confId);
          const c2 = lattice.joinConf(c1, en.confId);
          const i1 = lattice.meetInteg(s.integId, st.integId);
          const i2 = lattice.meetInteg(i1, en.integId);
          regs[inst.dst] = {
            confId: applyPcConf(c2),
            integId: applyPcInteg(i2),
            value: sliced,
          };
          pc += 1;
          break;
        }
        case "str_index_of": {
          const s = requireReg(regs, inst.src);
          const nr = requireReg(regs, inst.needleReg);
          const hay = asString(s.value).toWellFormed();
          const needle = asString(nr.value).toWellFormed();
          let charIdx = 0n;
          if (needle.length > 0) {
            const u16Idx = hay.indexOf(needle);
            charIdx = u16Idx < 0
              ? -1n
              : BigInt(Array.from(hay.slice(0, u16Idx)).length);
          }
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(s.confId, nr.confId)),
            integId: applyPcInteg(lattice.meetInteg(s.integId, nr.integId)),
            value: charIdx,
          };
          pc += 1;
          break;
        }
        case "str_replace_all": {
          const s = requireReg(regs, inst.src);
          const fr = requireReg(regs, inst.fromReg);
          const tr = requireReg(regs, inst.toReg);
          const srcText = asString(s.value).toWellFormed();
          const fromText = asString(fr.value).toWellFormed();
          const toText = asString(tr.value).toWellFormed();
          const outBytes = checkedReplaceAllUtf8Len(srcText, fromText, toText);
          if (outBytes > MAX_VM_STRING_BYTES) {
            throw new VmFaultError(
              "StringLengthExceeded",
              "string exceeds 262144-byte VM limit",
            );
          }
          const c1 = lattice.joinConf(s.confId, fr.confId);
          const c2 = lattice.joinConf(c1, tr.confId);
          const i1 = lattice.meetInteg(s.integId, fr.integId);
          const i2 = lattice.meetInteg(i1, tr.integId);
          chargeExtraFuel(Math.floor(outBytes / 1024));
          const replaced = fromText.length === 0
            ? srcText
            : srcText.split(fromText).join(toText);
          regs[inst.dst] = {
            confId: applyPcConf(c2),
            integId: applyPcInteg(i2),
            value: replaced,
          };
          pc += 1;
          break;
        }
        case "relation_keys": {
          const pr = requireReg(regs, inst.prefixReg);
          const prefix = asString(pr.value).toWellFormed();
          const scan = input.relationKeyScans?.find(
            (entry) =>
              entry.relationId === inst.relationId &&
              entry.prefix === prefix &&
              entry.limit === inst.limit,
          );
          if (scan === undefined) {
            return {
              kind: "needs_relation_keys",
              fuelUsed,
              relationId: inst.relationId,
              prefix,
              limit: inst.limit,
            };
          }
          const examinedFuel = scan.keys.length + overlay.size;
          chargeExtraFuel(examinedFuel);

          let conf = lattice.joinConf(scan.confId ?? PUBLIC_CONF, pr.confId);
          let integ = lattice.meetInteg(
            scan.integId ?? EMPTY_INTEG,
            pr.integId,
          );
          const keySet = new Set<string>();
          for (const rawKey of scan.keys) {
            const key = rawKey.toWellFormed();
            if (key.startsWith(prefix)) {
              const ov = overlay.get(tupleMapKey(inst.relationId, key));
              if (ov?.kind !== "deleted") {
                keySet.add(key);
              }
            }
          }
          for (const entry of overlay.values()) {
            if (entry.kind === "written") {
              if (
                entry.tuple.relationId === inst.relationId &&
                entry.tuple.primaryKey.startsWith(prefix)
              ) {
                conf = lattice.joinConf(conf, entry.tuple.header.shapeConfId);
                integ = lattice.meetInteg(
                  integ,
                  entry.tuple.header.derivedIntegId,
                );
                keySet.add(entry.tuple.primaryKey);
              }
            } else if (
              entry.relationId === inst.relationId &&
              entry.primaryKey.startsWith(prefix)
            ) {
              conf = lattice.joinConf(conf, entry.confId);
              integ = lattice.meetInteg(integ, entry.integId);
            }
          }
          const sortedKeys = Array.from(keySet).sort(compareUtf8Bytes);
          if (sortedKeys.length > inst.limit) {
            sortedKeys.length = inst.limit;
          }
          regs[inst.dst] = {
            confId: applyPcConf(conf),
            integId: applyPcInteg(integ),
            value: sortedKeys.join("\n"),
          };
          pc += 1;
          break;
        }
        case "tuple_author_did": {
          const kr = requireReg(regs, inst.keyReg);
          const pk = asString(kr.value);
          const mapKey = tupleMapKey(inst.relationId, pk);
          const ov = overlay.get(mapKey);
          if (ov !== undefined) {
            if (ov.kind === "written") {
              regs[inst.dst] = {
                confId: applyPcConf(
                  lattice.joinConf(kr.confId, ov.tuple.header.shapeConfId),
                ),
                integId: applyPcInteg(
                  lattice.meetInteg(kr.integId, ov.tuple.header.derivedIntegId),
                ),
                value: input.callerDid ?? "",
              };
            } else {
              regs[inst.dst] = {
                confId: applyPcConf(lattice.joinConf(kr.confId, ov.confId)),
                integId: applyPcInteg(
                  lattice.meetInteg(kr.integId, ov.integId),
                ),
                value: "",
              };
            }
            pc += 1;
            break;
          }
          const foundTuple = baseMap.get(mapKey);
          if (
            foundTuple === undefined && onDemandReads &&
            !knownMissingSet.has(mapKey)
          ) {
            return {
              kind: "needs_tuple",
              fuelUsed,
              relationId: inst.relationId,
              primaryKey: pk,
            };
          }
          if (foundTuple !== undefined) {
            regs[inst.dst] = {
              confId: applyPcConf(
                lattice.joinConf(kr.confId, foundTuple.header.shapeConfId),
              ),
              integId: applyPcInteg(
                lattice.meetInteg(kr.integId, foundTuple.header.derivedIntegId),
              ),
              value: foundTuple.issuerDid ?? "",
            };
          } else {
            regs[inst.dst] = {
              confId: applyPcConf(kr.confId),
              integId: applyPcInteg(kr.integId),
              value: "",
            };
          }
          pc += 1;
          break;
        }
        case "caller_has_clearance": {
          const cleared = inst.confId === 0 ||
            (input.clearedConfIds?.includes(inst.confId) ?? false);
          regs[inst.dst] = {
            confId: applyPcConf(PUBLIC_CONF),
            integId: pcInteg ?? EMPTY_INTEG,
            value: cleared,
          };
          pc += 1;
          break;
        }
        case "mint_cap": {
          const ts = requireReg(regs, inst.targetSpaceReg);
          const targetSpaceDid = asString(ts.value);
          const joinedConf = applyPcConf(ts.confId);
          const joinedInteg = applyPcInteg(ts.integId);
          const prefix = TEXT_ENCODER.encode(
            `cf-entity-v1\0${input.eventId}\0${inst.domainTag}\0`,
          );
          const payload = new Uint8Array(prefix.length + 8);
          payload.set(prefix, 0);
          new DataView(payload.buffer).setBigUint64(
            prefix.length,
            mintCounter,
            true,
          );
          mintCounter += 1n;
          const hash = blake3(payload);
          const handleId = `of:fid1:${bytesToHex(hash.subarray(0, 16))}`;
          const cap: CapabilityRef = {
            kind: "cap",
            right: inst.right,
            handleId,
            targetSpaceDid,
            linkConfId: joinedConf,
            linkIntegId: joinedInteg,
          };
          regs[inst.dst] = {
            confId: joinedConf,
            integId: joinedInteg,
            value: cap,
          };
          pc += 1;
          break;
        }
        case "cap_handle_id":
        case "cap_target_space": {
          const s = requireReg(regs, inst.src);
          const cap = asCapability(s.value);
          regs[inst.dst] = {
            confId: applyPcConf(lattice.joinConf(s.confId, cap.linkConfId)),
            integId: applyPcInteg(
              lattice.meetInteg(s.integId, cap.linkIntegId),
            ),
            value: inst.op === "cap_handle_id"
              ? cap.handleId
              : cap.targetSpaceDid,
          };
          pc += 1;
          break;
        }
        case "ret": {
          const rawRet = requireReg(regs, inst.src);
          const retVal: VmSidecarValue = {
            confId: applyPcConf(rawRet.confId),
            integId: applyPcInteg(rawRet.integId),
            value: rawRet.value,
          };
          const writtenTuples: StoredTuple[] = [];
          const deletedKeys: VmDeletedKey[] = [];
          const sortedEntries = Array.from(overlay.values()).sort((a, b) => {
            const relA = a.kind === "written"
              ? a.tuple.relationId
              : a.relationId;
            const relB = b.kind === "written"
              ? b.tuple.relationId
              : b.relationId;
            if (relA !== relB) {
              return relA - relB;
            }
            const pkA = a.kind === "written"
              ? a.tuple.primaryKey
              : a.primaryKey;
            const pkB = b.kind === "written"
              ? b.tuple.primaryKey
              : b.primaryKey;
            return compareUtf8Bytes(pkA, pkB);
          });
          for (const entry of sortedEntries) {
            if (entry.kind === "written") {
              writtenTuples.push(entry.tuple);
            } else {
              deletedKeys.push({
                relationId: entry.relationId,
                primaryKey: entry.primaryKey,
              });
            }
          }
          return {
            kind: "done",
            output: {
              ok: true,
              fuelUsed,
              returnValue: retVal,
              writtenTuples,
              deletedKeys,
              stagedOutbox,
            },
          };
        }
      }
    } catch (err) {
      if (err instanceof VmFaultError) {
        const faultConf = err.confId ?? safeCurrentPcConf();
        return {
          kind: "done",
          output: makeFaultOutput(
            input,
            err.code,
            err.message,
            fuelUsed,
            faultConf,
          ),
        };
      }
      throw err;
    }
  }
}

/** Class wrapper providing the same surface as `WasmCoreEngine`. */
export class ReferenceInterpreter {
  /** Verifies `func` via `verifySsaFunctionReference()`. */
  verifyFunction(func: TypedSsaFunction): VerifyResult {
    return verifySsaFunctionReference(func);
  }

  /** Executes `input` via `executeSsaFunctionReference()`. */
  executeFunction(input: VmExecutionInput): VmExecutionOutput {
    return executeSsaFunctionReference(input);
  }
}

/** Computes deterministic `seeded_rand_u64` matching `rust/vm.rs` bit-for-bit. */
export function deriveSeededRandReference(
  eventId: string,
  domainTag: string,
  randCounter: bigint,
): bigint {
  const w = new ByteWriter(24 + eventId.length + domainTag.length);
  w.writeStr(eventId);
  w.writeStr(domainTag);
  w.writeU64(randCounter);
  const hash = blake3(w.toUint8Array());
  const view = new DataView(hash.buffer, hash.byteOffset, hash.byteLength);
  let z = view.getBigUint64(0, true);
  z = BigInt.asUintN(64, (z ^ (z >> 30n)) * 0xbf58_476d_1ce4_e5b9n);
  z = BigInt.asUintN(64, (z ^ (z >> 27n)) * 0x94d0_49bb_1331_11ebn);
  z = BigInt.asUintN(64, z ^ (z >> 31n));
  return BigInt.asIntN(64, z);
}

class VmFaultError extends Error {
  readonly code: string;
  readonly confId?: ConfClassId;

  constructor(code: string, message: string, confId?: ConfClassId) {
    super(message);
    this.code = code;
    this.confId = confId;
  }
}

class ReferenceLattice {
  #confJoins = new Map<string, ConfClassId>();
  #confFlows = new Map<string, boolean>();
  #integMeets = new Map<string, IntegRecordId>();

  constructor(config?: VmLatticeConfig) {
    for (const [a, b, joined] of config?.confJoins ?? []) {
      const lo = a < b ? a : b;
      const hi = a < b ? b : a;
      this.#confJoins.set(`${lo}:${hi}`, joined);
    }
    for (const [src, max, allowed] of config?.confFlows ?? []) {
      this.#confFlows.set(`${src}:${max}`, allowed);
    }
    for (const [a, b, met] of config?.integMeets ?? []) {
      const lo = a < b ? a : b;
      const hi = a < b ? b : a;
      this.#integMeets.set(`${lo}:${hi}`, met);
    }
  }

  joinConf(a: ConfClassId, b: ConfClassId): ConfClassId {
    if (a === 0) {
      return b;
    }
    if (b === 0 || a === b) {
      return a;
    }
    const lo = a < b ? a : b;
    const hi = a < b ? b : a;
    const joined = this.#confJoins.get(`${lo}:${hi}`);
    if (joined === undefined) {
      throw new VmFaultError(
        "MissingLatticeEntry",
        "missing confidentiality join entry in lattice table",
      );
    }
    return joined;
  }

  canFlowConf(src: ConfClassId, targetMax: ConfClassId): boolean {
    if (src === 0 || src === targetMax) {
      return true;
    }
    return this.#confFlows.get(`${src}:${targetMax}`) ?? false;
  }

  meetInteg(a: IntegRecordId, b: IntegRecordId): IntegRecordId {
    if (a === 0 || b === 0) {
      return 0;
    }
    if (a === b) {
      return a;
    }
    const lo = a < b ? a : b;
    const hi = a < b ? b : a;
    return this.#integMeets.get(`${lo}:${hi}`) ?? 0;
  }
}

function makeFaultOutput(
  _input: VmExecutionInput,
  code: string,
  message: string,
  fuelUsed: number,
  confId = 0,
): VmExecutionOutput {
  return {
    ok: false,
    fuelUsed,
    writtenTuples: [],
    deletedKeys: [],
    stagedOutbox: [],
    fault: confId !== 0 ? { code, message, confId } : { code, message },
  };
}

function tupleMapKey(relationId: number, primaryKey: string): string {
  return `${relationId}\u0000${primaryKey}`;
}

function compareUtf8Bytes(a: string, b: string): number {
  const ba = TEXT_ENCODER.encode(a);
  const bb = TEXT_ENCODER.encode(b);
  const len = Math.min(ba.length, bb.length);
  for (let i = 0; i < len; i++) {
    if (ba[i] !== bb[i]) {
      return ba[i] - bb[i];
    }
  }
  return ba.length - bb.length;
}

function branchSpansExitReference(
  instructions: readonly SsaInstruction[],
  pc: number,
  targetPc: number,
): boolean {
  if (targetPc <= pc + 1 || targetPc > instructions.length) {
    return false;
  }
  let scanEnd = targetPc;
  const lastInThen = instructions[targetPc - 1];
  if (
    lastInThen !== undefined &&
    lastInThen.op === "branch_if_not" &&
    lastInThen.targetPc > targetPc &&
    lastInThen.targetPc <= instructions.length
  ) {
    scanEnd = lastInThen.targetPc;
  }
  for (let i = pc + 1; i < scanEnd; i++) {
    const op = instructions[i].op;
    if (op === "ret" || op === "assert_true") {
      return true;
    }
  }
  return false;
}

function checkedReplaceAllUtf8Len(
  src: string,
  from: string,
  to: string,
): number {
  const srcBytes = utf8ByteLength(src);
  if (from.length === 0) {
    return srcBytes;
  }
  const fromBytes = utf8ByteLength(from);
  const toBytes = utf8ByteLength(to);
  let matchCount = 0;
  let cursor = 0;
  while (cursor + from.length <= src.length) {
    const idx = src.indexOf(from, cursor);
    if (idx < 0) {
      break;
    }
    matchCount += 1;
    cursor = idx + from.length;
  }
  return (srcBytes - matchCount * fromBytes) + matchCount * toBytes;
}

function currentPcLabel(
  pcStack: readonly (readonly [ConfClassId, IntegRecordId])[],
  exitTaintConf: ConfClassId,
  lattice: ReferenceLattice,
): { readonly pcConf: ConfClassId; readonly pcInteg?: IntegRecordId } {
  let pcConf: ConfClassId = exitTaintConf;
  let pcInteg: IntegRecordId | undefined;
  for (const [c, i] of pcStack) {
    pcConf = lattice.joinConf(pcConf, c);
    pcInteg = pcInteg === undefined ? i : lattice.meetInteg(pcInteg, i);
  }
  return { pcConf, pcInteg };
}

function isCapType(ty: SsaValueType): boolean {
  return ty === "cap_compare" ||
    ty === "cap_read" ||
    ty === "cap_write" ||
    ty === "cap_stream";
}

function capAllowsNarrow(
  srcTy: SsaValueType,
  targetRight: "compare" | "read",
): boolean {
  if (srcTy === "cap_write" || srcTy === "cap_stream") {
    return targetRight === "compare" || targetRight === "read";
  }
  if (srcTy === "cap_read") {
    return targetRight === "compare" || targetRight === "read";
  }
  if (srcTy === "cap_compare") {
    return targetRight === "compare";
  }
  return false;
}

function capRightAllowsNarrow(
  srcRight: CapabilityRef["right"],
  targetRight: "compare" | "read",
): boolean {
  if (srcRight === "write" || srcRight === "stream") {
    return targetRight === "compare" || targetRight === "read";
  }
  if (srcRight === "read") {
    return targetRight === "compare" || targetRight === "read";
  }
  return targetRight === "compare";
}

function capRightToSsaType(right: CapabilityRef["right"]): SsaValueType {
  switch (right) {
    case "compare":
      return "cap_compare";
    case "read":
      return "cap_read";
    case "write":
      return "cap_write";
    case "stream":
      return "cap_stream";
  }
}

function buildTupleFromSlotWritesReference(opts: {
  readonly relationId: RelationId;
  readonly primaryKey: string;
  readonly existing: StoredTuple | undefined;
  readonly slotValues: readonly {
    readonly slotId: SlotId;
    readonly reg: number;
  }[];
  readonly declaredConfId: ConfClassId | undefined;
  readonly opIdx: number;
  readonly commitSeq: number;
  readonly existenceConf: ConfClassId;
  readonly regs: readonly (VmSidecarValue | undefined)[];
  readonly lattice: ReferenceLattice;
  readonly applyPcConf: (c: ConfClassId) => ConfClassId;
  readonly applyPcInteg: (i: IntegRecordId) => IntegRecordId;
}): StoredTuple {
  let maxSlot = opts.existing !== undefined ? opts.existing.slots.length : 0;
  for (const sv of opts.slotValues) {
    if (sv.slotId + 1 > maxSlot) {
      maxSlot = sv.slotId + 1;
    }
  }

  const slots: TupleSlotMeta[] = opts.existing !== undefined
    ? opts.existing.slots.slice()
    : [];
  const values: ScalarValue[] = opts.existing !== undefined
    ? opts.existing.values.slice()
    : [];
  while (slots.length < maxSlot) {
    slots.push({
      slotId: slots.length,
      confId: PUBLIC_CONF,
      integId: EMPTY_INTEG,
      lastSlotWriteSeq: opts.commitSeq,
    });
    values.push(null);
  }

  for (const sv of opts.slotValues) {
    const sr = requireReg(opts.regs, sv.reg);
    if (isStoredTupleValue(sr.value)) {
      throw new VmFaultError("TypeMismatch", "expected scalar, found tuple");
    }
    const prevExpiry = slots[sv.slotId]?.expiryEpochSec;
    slots[sv.slotId] = prevExpiry !== undefined
      ? {
        slotId: sv.slotId,
        confId: opts.applyPcConf(sr.confId),
        integId: opts.applyPcInteg(sr.integId),
        lastSlotWriteSeq: opts.commitSeq,
        expiryEpochSec: prevExpiry,
      }
      : {
        slotId: sv.slotId,
        confId: opts.applyPcConf(sr.confId),
        integId: opts.applyPcInteg(sr.integId),
        lastSlotWriteSeq: opts.commitSeq,
      };
    values[sv.slotId] = sr.value;
  }

  let derivedConf = opts.existenceConf;
  let derivedInteg = slots.length > 0 ? slots[0].integId : EMPTY_INTEG;
  let linkCarried = PUBLIC_CONF;
  for (let idx = 0; idx < slots.length; idx++) {
    derivedConf = opts.lattice.joinConf(derivedConf, slots[idx].confId);
    if (idx > 0) {
      derivedInteg = opts.lattice.meetInteg(derivedInteg, slots[idx].integId);
    }
    const v = values[idx];
    if (isCapabilityRef(v)) {
      linkCarried = opts.lattice.joinConf(linkCarried, v.linkConfId);
    }
  }

  const createdSeq = opts.existing !== undefined
    ? opts.existing.createdSeq
    : opts.commitSeq;
  const descriptorId = opts.existing !== undefined
    ? opts.existing.descriptorId
    : 1;
  const shapeConfId = opts.existing !== undefined
    ? opts.existing.header.shapeConfId
    : opts.existenceConf;
  const logicalTuple: Omit<StoredTuple, "encodedBytes"> = {
    relationId: opts.relationId,
    descriptorId,
    primaryKey: opts.primaryKey,
    createdSeq,
    opIdx: opts.opIdx,
    updatedSeq: opts.commitSeq,
    header: {
      declaredConfId: opts.declaredConfId ?? derivedConf,
      declaredIntegId: derivedInteg,
      derivedConfId: derivedConf,
      derivedIntegId: derivedInteg,
      shapeConfId,
      linkCarriedConfId: linkCarried,
    },
    slots,
    values,
    ...(opts.existing?.issuerDid !== undefined
      ? { issuerDid: opts.existing.issuerDid }
      : {}),
    ...(opts.existing?.writerPlanHash !== undefined
      ? { writerPlanHash: opts.existing.writerPlanHash }
      : {}),
  };
  return {
    ...logicalTuple,
    encodedBytes: encodeBinaryTuple(logicalTuple),
  };
}

const SIGNED_DECIMAL_RE = /^[+-]?[0-9]+$/;
const MIN_I64 = -9_223_372_036_854_775_808n;
const MAX_I64 = 9_223_372_036_854_775_807n;

function parseI64DecReference(trimmed: string): bigint {
  if (!SIGNED_DECIMAL_RE.test(trimmed)) {
    return 0n;
  }
  const parsed = BigInt(trimmed);
  return parsed >= MIN_I64 && parsed <= MAX_I64 ? parsed : 0n;
}

function lowercaseUtf8Reference(text: string): string {
  let out = "";
  for (const ch of text.toWellFormed()) {
    out += ch.toLowerCase();
  }
  return out;
}

function f64ToI64SatReference(v: number): bigint {
  if (Number.isNaN(v)) {
    return 0n;
  }
  if (v >= 9_223_372_036_854_775_808) {
    return MAX_I64;
  }
  if (v <= -9_223_372_036_854_775_808) {
    return MIN_I64;
  }
  return BigInt(Math.trunc(v));
}

function isRegionalIndicatorCp(cp: number): boolean {
  return cp >= 0x1f1e6 && cp <= 0x1f1ff;
}

function isGraphemeExtendCp(cp: number): boolean {
  return (
    (cp >= 0x0300 && cp <= 0x036f) ||
    (cp >= 0x1ab0 && cp <= 0x1aff) ||
    (cp >= 0x1dc0 && cp <= 0x1dff) ||
    (cp >= 0x20d0 && cp <= 0x20ff) ||
    (cp >= 0xfe00 && cp <= 0xfe0f) ||
    (cp >= 0xfe20 && cp <= 0xfe2f) ||
    (cp >= 0x1f3fb && cp <= 0x1f3ff) ||
    (cp >= 0xe0020 && cp <= 0xe007f) ||
    (cp >= 0xe0100 && cp <= 0xe01ef)
  );
}

function graphemeScanReference(
  text: string,
  targetIdx: number | undefined,
): [bigint, string] {
  const chars = Array.from(text.toWellFormed());
  const n = chars.length;
  let i = 0;
  let count = 0;
  while (i < n) {
    const start = i;
    const cp = chars[i].codePointAt(0)!;
    i += 1;
    if (cp === 0x000d) {
      if (i < n && chars[i].codePointAt(0)! === 0x000a) {
        i += 1;
      }
    } else if (cp === 0x000a) {
      // Standalone LF forms a single cluster.
    } else if (isRegionalIndicatorCp(cp)) {
      if (i < n && isRegionalIndicatorCp(chars[i].codePointAt(0)!)) {
        i += 1;
      }
    } else {
      while (true) {
        while (i < n && isGraphemeExtendCp(chars[i].codePointAt(0)!)) {
          i += 1;
        }
        if (
          i + 1 < n &&
          chars[i].codePointAt(0)! === 0x200d &&
          chars[i + 1] !== "\r" &&
          chars[i + 1] !== "\n"
        ) {
          const nextCp = chars[i + 1].codePointAt(0)!;
          i += 2;
          if (
            isRegionalIndicatorCp(nextCp) &&
            i < n &&
            isRegionalIndicatorCp(chars[i].codePointAt(0)!)
          ) {
            i += 1;
          }
          continue;
        }
        break;
      }
    }
    if (targetIdx === count) {
      return [BigInt(count + 1), chars.slice(start, i).join("")];
    }
    count += 1;
  }
  return [BigInt(count), ""];
}

function isEmojiScalarCp(cp: number): boolean {
  return cp === 0x0023 ||
    cp === 0x002a ||
    (cp >= 0x0030 && cp <= 0x0039) ||
    isExtendedPictographicCp(cp);
}

function isExtendedPictographicCp(cp: number): boolean {
  return (
    cp === 0x00a9 ||
    cp === 0x00ae ||
    cp === 0x203c ||
    cp === 0x2049 ||
    cp === 0x2122 ||
    cp === 0x2139 ||
    (cp >= 0x2194 && cp <= 0x2199) ||
    (cp >= 0x21a9 && cp <= 0x21aa) ||
    (cp >= 0x231a && cp <= 0x231b) ||
    cp === 0x2328 ||
    cp === 0x23cf ||
    (cp >= 0x23e9 && cp <= 0x23f3) ||
    (cp >= 0x23f8 && cp <= 0x23fa) ||
    cp === 0x24c2 ||
    (cp >= 0x25aa && cp <= 0x25ab) ||
    cp === 0x25b6 ||
    cp === 0x25c0 ||
    (cp >= 0x25fb && cp <= 0x25fe) ||
    (cp >= 0x2600 && cp <= 0x27bf) ||
    (cp >= 0x2934 && cp <= 0x2935) ||
    (cp >= 0x2b05 && cp <= 0x2b07) ||
    (cp >= 0x2b1b && cp <= 0x2b1c) ||
    cp === 0x2b50 ||
    cp === 0x2b55 ||
    cp === 0x3030 ||
    cp === 0x303d ||
    cp === 0x3297 ||
    cp === 0x3299 ||
    (cp >= 0x1f000 && cp <= 0x1faff)
  );
}

function getInstSpec(inst: SsaInstruction): InstSpec {
  switch (inst.op) {
    case "const_null":
      return { dst: [inst.dst, "null"], srcs: [] };
    case "const_bool":
      return { dst: [inst.dst, "bool"], srcs: [] };
    case "const_i64":
    case "seeded_rand_u64":
      return { dst: [inst.dst, "i64"], srcs: [] };
    case "const_f64":
      return { dst: [inst.dst, "f64"], srcs: [] };
    case "const_utf8":
      return { dst: [inst.dst, "utf8"], srcs: [] };
    case "load_arg":
      return { dst: [inst.dst, inst.expectedType], srcs: [] };
    case "add_i64":
    case "sub_i64":
    case "mul_i64":
    case "div_i64":
    case "rem_i64":
      return {
        dst: [inst.dst, "i64"],
        srcs: [[inst.lhs, "i64"], [inst.rhs, "i64"]],
      };
    case "add_f64":
    case "sub_f64":
    case "mul_f64":
    case "div_f64":
      return {
        dst: [inst.dst, "f64"],
        srcs: [[inst.lhs, "f64"], [inst.rhs, "f64"]],
      };
    case "eq":
    case "cap_eq":
      return {
        dst: [inst.dst, "bool"],
        srcs: [[inst.lhs, undefined], [inst.rhs, undefined]],
      };
    case "lt_i64":
    case "le_i64":
      return {
        dst: [inst.dst, "bool"],
        srcs: [[inst.lhs, "i64"], [inst.rhs, "i64"]],
      };
    case "lt_f64":
    case "le_f64":
      return {
        dst: [inst.dst, "bool"],
        srcs: [[inst.lhs, "f64"], [inst.rhs, "f64"]],
      };
    case "and_bool":
    case "or_bool":
      return {
        dst: [inst.dst, "bool"],
        srcs: [[inst.lhs, "bool"], [inst.rhs, "bool"]],
      };
    case "not_bool":
      return { dst: [inst.dst, "bool"], srcs: [[inst.src, "bool"]] };
    case "str_concat":
      return {
        dst: [inst.dst, "utf8"],
        srcs: [[inst.lhs, "utf8"], [inst.rhs, "utf8"]],
      };
    case "str_len_utf16":
    case "utf8_to_i64":
    case "str_split_count":
    case "str_grapheme_count":
      return { dst: [inst.dst, "i64"], srcs: [[inst.src, "utf8"]] };
    case "str_slice_utf16":
      return {
        dst: [inst.dst, "utf8"],
        srcs: [[inst.src, "utf8"], [inst.start, "i64"], [inst.end, "i64"]],
      };
    case "str_codepoint_slice":
      return {
        dst: [inst.dst, "utf8"],
        srcs: [[inst.src, "utf8"], [inst.startReg, "i64"], [
          inst.endReg,
          "i64",
        ]],
      };
    case "regex_extract":
    case "regex_extract_all":
    case "str_trim":
    case "str_to_lower":
      return { dst: [inst.dst, "utf8"], srcs: [[inst.src, "utf8"]] };
    case "regex_match":
      return { dst: [inst.dst, "bool"], srcs: [[inst.src, "utf8"]] };
    case "i64_to_utf8":
      return { dst: [inst.dst, "utf8"], srcs: [[inst.src, "i64"]] };
    case "i64_to_f64":
      return { dst: [inst.dst, "f64"], srcs: [[inst.src, "i64"]] };
    case "f64_to_i64":
      return { dst: [inst.dst, "i64"], srcs: [[inst.src, "f64"]] };
    case "str_split_at":
    case "str_grapheme_at":
      return {
        dst: [inst.dst, "utf8"],
        srcs: [[inst.src, "utf8"], [inst.indexReg, "i64"]],
      };
    case "str_index_of":
      return {
        dst: [inst.dst, "i64"],
        srcs: [[inst.src, "utf8"], [inst.needleReg, "utf8"]],
      };
    case "str_replace_all":
      return {
        dst: [inst.dst, "utf8"],
        srcs: [[inst.src, "utf8"], [inst.fromReg, "utf8"], [
          inst.toReg,
          "utf8",
        ]],
      };
    case "relation_keys":
      return { dst: [inst.dst, "utf8"], srcs: [[inst.prefixReg, "utf8"]] };
    case "tuple_author_did":
      return { dst: [inst.dst, "utf8"], srcs: [[inst.keyReg, "utf8"]] };
    case "caller_has_clearance":
      return { dst: [inst.dst, "bool"], srcs: [] };
    case "cap_narrow":
      return {
        dst: [inst.dst, capRightToSsaType(inst.targetRight)],
        srcs: [[inst.src, undefined]],
      };
    case "mint_cap":
      return {
        dst: [inst.dst, capRightToSsaType(inst.right)],
        srcs: [[inst.targetSpaceReg, "utf8"]],
      };
    case "cap_handle_id":
    case "cap_target_space":
      return { dst: [inst.dst, "utf8"], srcs: [[inst.src, undefined]] };
    case "tuple_get":
      return {
        dst: [inst.dst, inst.expectedType],
        srcs: [[inst.tupleReg, "tuple"]],
      };
    case "tuple_slot_is_null":
      return { dst: [inst.dst, "bool"], srcs: [[inst.tupleReg, "tuple"]] };
    case "arg_is_null":
      return { dst: [inst.dst, "bool"], srcs: [] };
    case "read_tuple":
    case "make_tuple":
      return { dst: [inst.dst, "tuple"], srcs: [[inst.keyReg, "utf8"]] };
    case "tuple_exists":
      return { dst: [inst.dst, "bool"], srcs: [[inst.keyReg, "utf8"]] };
    case "write_tuple":
    case "delete_tuple":
      return { srcs: [[inst.keyReg, "utf8"]] };
    case "stage_outbox":
      return {
        srcs: [
          [inst.destinationReg, "utf8"],
          [inst.payloadReg, "utf8"],
          [inst.idempotencyKeyReg, "utf8"],
        ],
      };
    case "pc_push":
    case "branch_if_not":
    case "assert_true":
      return { srcs: [[inst.condReg, "bool"]] };
    case "pc_pop":
      return { srcs: [] };
    case "select":
      return {
        srcs: [
          [inst.condReg, "bool"],
          [inst.whenTrueReg, undefined],
          [inst.whenFalseReg, undefined],
        ],
      };
    case "ret":
      return { srcs: [[inst.src, undefined]] };
  }
}

function isStoredTupleValue(val: unknown): val is StoredTuple {
  if (typeof val !== "object" || val === null || Array.isArray(val)) {
    return false;
  }
  const c = val as {
    readonly relationId?: unknown;
    readonly primaryKey?: unknown;
    readonly slots?: unknown;
  };
  return typeof c.relationId === "number" &&
    typeof c.primaryKey === "string" &&
    Array.isArray(c.slots);
}

function runtimeValueMatchesType(
  val: ScalarValue | StoredTuple,
  ty: SsaValueType,
): boolean {
  if (ty === "tuple") {
    return isStoredTupleValue(val);
  }
  if (isStoredTupleValue(val)) {
    return false;
  }
  switch (ty) {
    case "null":
      return val === null;
    case "bool":
      return typeof val === "boolean";
    case "i64":
      return typeof val === "bigint";
    case "f64":
      return typeof val === "number";
    case "decimal128":
      return isDecimal128Value(val);
    case "utf8":
      return typeof val === "string";
    case "bytes":
      return val instanceof Uint8Array;
    case "cap_compare":
      return isCapabilityRef(val);
    case "cap_read":
      return isCapabilityRef(val) &&
        (val.right === "read" || val.right === "write" ||
          val.right === "stream");
    case "cap_write":
      return isCapabilityRef(val) && val.right === "write";
    case "cap_stream":
      return isCapabilityRef(val) && val.right === "stream";
  }
}

function requireReg(
  regs: readonly (VmSidecarValue | undefined)[],
  reg: number,
): VmSidecarValue {
  const val = regs[reg];
  if (val === undefined) {
    throw new VmFaultError("UninitializedRegister", "register uninitialized");
  }
  return val;
}

function asBoolean(val: ScalarValue | StoredTuple): boolean {
  if (typeof val !== "boolean") {
    throw new VmFaultError("TypeMismatch", "expected bool");
  }
  return val;
}

function asBigInt64(val: ScalarValue | StoredTuple): bigint {
  if (typeof val !== "bigint") {
    throw new VmFaultError("TypeMismatch", "expected i64");
  }
  return BigInt.asIntN(64, val);
}

function asNumber(val: ScalarValue | StoredTuple): number {
  if (typeof val !== "number") {
    throw new VmFaultError("TypeMismatch", "expected f64");
  }
  return val;
}

function asString(val: ScalarValue | StoredTuple): string {
  if (typeof val !== "string") {
    throw new VmFaultError("TypeMismatch", "expected utf8");
  }
  return val;
}

function asCapability(val: ScalarValue | StoredTuple): CapabilityRef {
  if (!isCapabilityRef(val)) {
    throw new VmFaultError("TypeMismatch", "expected cap");
  }
  return val;
}

function asTuple(val: ScalarValue | StoredTuple): StoredTuple {
  if (!isStoredTupleValue(val)) {
    throw new VmFaultError("TypeMismatch", "expected tuple");
  }
  return val;
}

function scalarEq(
  a: ScalarValue | StoredTuple,
  b: ScalarValue | StoredTuple,
): boolean {
  if (a === null && b === null) {
    return true;
  }
  if (typeof a === "boolean" && typeof b === "boolean") {
    return a === b;
  }
  if (typeof a === "bigint" && typeof b === "bigint") {
    return a === b;
  }
  if (typeof a === "number" && typeof b === "number") {
    return a === b;
  }
  if (typeof a === "string" && typeof b === "string") {
    return a === b;
  }
  if (isDecimal128Value(a) && isDecimal128Value(b)) {
    return a.mantissa === b.mantissa && a.scale === b.scale;
  }
  if (a instanceof Uint8Array && b instanceof Uint8Array) {
    if (a.length !== b.length) {
      return false;
    }
    for (let i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) {
        return false;
      }
    }
    return true;
  }
  throw new VmFaultError("TypeMismatch", "eq operand type mismatch");
}

//
// Linear-time Thompson NFA compiler & matcher matching `rust/verifier.rs`
//

interface CharMatcher {
  readonly kind: "literal" | "any_non_nl" | "class";
  readonly ch?: string;
  readonly negated?: boolean;
  readonly pictographic?: boolean;
  readonly emoji?: boolean;
  readonly ranges?: readonly (readonly [number, number])[];
  readonly singles?: readonly number[];
}

type NfaState =
  | {
    readonly kind: "char";
    readonly matcher: CharMatcher;
    readonly next: number;
  }
  | { readonly kind: "split"; readonly out1: number; readonly out2: number }
  | { readonly kind: "anchor_start"; readonly next: number }
  | { readonly kind: "anchor_end"; readonly next: number }
  | { readonly kind: "match" };

interface NfaProgram {
  readonly states: readonly NfaState[];
  readonly start: number;
}

type RegexAst =
  | { readonly kind: "empty" }
  | { readonly kind: "matcher"; readonly matcher: CharMatcher }
  | { readonly kind: "anchor_start" }
  | { readonly kind: "anchor_end" }
  | { readonly kind: "concat"; readonly items: readonly RegexAst[] }
  | { readonly kind: "alt"; readonly branches: readonly RegexAst[] }
  | {
    readonly kind: "repeat";
    readonly inner: RegexAst;
    readonly min: number;
    readonly unbounded: boolean;
  };

class RegexParser {
  #chars: readonly string[];
  #pos = 0;

  constructor(pattern: string) {
    this.#chars = Array.from(pattern.toWellFormed());
  }

  get done(): boolean {
    return this.#pos === this.#chars.length;
  }

  parseAlt(): RegexAst {
    const branches: RegexAst[] = [this.#parseConcat()];
    while (this.#peek() === "|") {
      this.#next();
      branches.push(this.#parseConcat());
    }
    return branches.length === 1 ? branches[0] : { kind: "alt", branches };
  }

  #peek(): string | undefined {
    return this.#chars[this.#pos];
  }

  #next(): string | undefined {
    const c = this.#chars[this.#pos];
    if (c !== undefined) {
      this.#pos += 1;
    }
    return c;
  }

  #parseConcat(): RegexAst {
    const items: RegexAst[] = [];
    while (true) {
      const c = this.#peek();
      if (c === undefined || c === ")" || c === "|") {
        break;
      }
      items.push(this.#parseRepeat());
    }
    if (items.length === 0) {
      return { kind: "empty" };
    }
    return items.length === 1 ? items[0] : { kind: "concat", items };
  }

  #parseRepeat(): RegexAst {
    let atom = this.#parseAtom();
    while (true) {
      const q = this.#peek();
      if (q === "*" || q === "+" || q === "?") {
        this.#next();
        if (atom.kind === "anchor_start" || atom.kind === "anchor_end") {
          throw new Error("cannot quantify anchor");
        }
        atom = {
          kind: "repeat",
          inner: atom,
          min: q === "+" ? 1 : 0,
          unbounded: q !== "?",
        };
      } else {
        break;
      }
    }
    return atom;
  }

  #parseAtom(): RegexAst {
    const c = this.#next();
    if (c === undefined) {
      throw new Error("unexpected end of pattern");
    }
    if (c === "*" || c === "+" || c === "?") {
      throw new Error("dangling quantifier");
    }
    if (c === ".") {
      return { kind: "matcher", matcher: { kind: "any_non_nl" } };
    }
    if (c === "^") {
      return { kind: "anchor_start" };
    }
    if (c === "$") {
      return { kind: "anchor_end" };
    }
    if (c === "(") {
      if (this.#peek() === "?" && this.#chars[this.#pos + 1] === ":") {
        this.#pos += 2;
      }
      const inner = this.parseAlt();
      if (this.#next() !== ")") {
        throw new Error("unclosed '(' group");
      }
      return inner;
    }
    if (c === "[") {
      return this.#parseClass();
    }
    if (c === "\\") {
      return this.#parseEscape();
    }
    return { kind: "matcher", matcher: { kind: "literal", ch: c } };
  }

  #parseUnicodeProperty(): "Emoji" | "Extended_Pictographic" {
    if (this.#next() !== "{") {
      throw new Error("expected '{' after \\p");
    }
    const start = this.#pos;
    while (true) {
      const ch = this.#next();
      if (ch === undefined) {
        break;
      }
      if (ch === "}") {
        const prop = this.#chars.slice(start, this.#pos - 1).join("");
        if (prop === "Emoji" || prop === "Extended_Pictographic") {
          return prop;
        }
        throw new Error("unsupported Unicode property escape");
      }
    }
    throw new Error("unclosed \\p{...} property escape");
  }

  #parseEscape(): RegexAst {
    const esc = this.#next();
    if (esc === undefined) {
      throw new Error("trailing backslash in regex");
    }
    if (esc === "d" || esc === "D") {
      return {
        kind: "matcher",
        matcher: {
          kind: "class",
          negated: esc === "D",
          pictographic: false,
          ranges: [[48, 57]],
          singles: [],
        },
      };
    }
    if (esc === "w" || esc === "W") {
      return {
        kind: "matcher",
        matcher: {
          kind: "class",
          negated: esc === "W",
          pictographic: false,
          ranges: [[65, 90], [97, 122], [48, 57]],
          singles: [95],
        },
      };
    }
    if (esc === "s" || esc === "S") {
      return {
        kind: "matcher",
        matcher: {
          kind: "class",
          negated: esc === "S",
          pictographic: false,
          ranges: [],
          singles: [32, 9, 10, 13],
        },
      };
    }
    if (esc === "p" || esc === "P") {
      const prop = this.#parseUnicodeProperty();
      return {
        kind: "matcher",
        matcher: {
          kind: "class",
          negated: esc === "P",
          pictographic: prop === "Extended_Pictographic",
          emoji: prop === "Emoji",
          ranges: [],
          singles: [],
        },
      };
    }
    const ch = esc === "n"
      ? "\n"
      : esc === "r"
      ? "\r"
      : esc === "t"
      ? "\t"
      : esc;
    return { kind: "matcher", matcher: { kind: "literal", ch } };
  }

  #parseClass(): RegexAst {
    const negated = this.#peek() === "^";
    if (negated) {
      this.#next();
    }
    let pictographic = false;
    let emoji = false;
    const ranges: [number, number][] = [];
    const singles: number[] = [];
    let first = true;

    while (true) {
      const c = this.#next();
      if (c === undefined) {
        break;
      }
      if (c === "]" && !first) {
        return {
          kind: "matcher",
          matcher: {
            kind: "class",
            negated,
            pictographic,
            emoji,
            ranges,
            singles,
          },
        };
      }
      first = false;
      if (c === "\\") {
        const esc = this.#next();
        if (esc === undefined) {
          throw new Error("unterminated escape in char class");
        }
        if (esc === "d") {
          ranges.push([48, 57]);
        } else if (esc === "w") {
          ranges.push([65, 90], [97, 122], [48, 57]);
          singles.push(95);
        } else if (esc === "s") {
          singles.push(32, 9, 10, 13);
        } else if (esc === "p") {
          const prop = this.#parseUnicodeProperty();
          if (prop === "Emoji") {
            emoji = true;
          } else {
            pictographic = true;
          }
        } else if (esc === "P") {
          throw new Error("negated \\P{...} not supported in character class");
        } else {
          const resolved = esc === "n"
            ? "\n"
            : esc === "r"
            ? "\r"
            : esc === "t"
            ? "\t"
            : esc;
          singles.push(resolved.codePointAt(0)!);
        }
        continue;
      }
      if (this.#peek() === "-") {
        const ahead = this.#chars[this.#pos + 1];
        if (ahead !== undefined && ahead !== "]") {
          this.#next(); // '-'
          let endCh = this.#next()!;
          if (endCh === "\\") {
            const escEnd = this.#next();
            if (escEnd === undefined) {
              throw new Error("invalid range escape");
            }
            if (
              escEnd === "d" ||
              escEnd === "w" ||
              escEnd === "s" ||
              escEnd === "p" ||
              escEnd === "P"
            ) {
              throw new Error("invalid character range");
            }
            endCh = escEnd === "n"
              ? "\n"
              : escEnd === "r"
              ? "\r"
              : escEnd === "t"
              ? "\t"
              : escEnd;
          }
          const lo = c.codePointAt(0)!;
          const hi = endCh.codePointAt(0)!;
          if (lo > hi) {
            throw new Error("invalid character range");
          }
          ranges.push([lo, hi]);
          continue;
        }
      }
      singles.push(c.codePointAt(0)!);
    }
    throw new Error("unclosed '[' character class");
  }
}

function compileRegexReference(pattern: string): NfaProgram {
  const parser = new RegexParser(pattern);
  const ast = parser.parseAlt();
  if (!parser.done) {
    throw new Error("unexpected trailing ')' in pattern");
  }
  const states: NfaState[] = [];
  const push = (st: NfaState): number => {
    const id = states.length;
    states.push(st);
    return id;
  };
  const compile = (node: RegexAst, next: number): number => {
    switch (node.kind) {
      case "empty":
        return next;
      case "matcher":
        return push({ kind: "char", matcher: node.matcher, next });
      case "anchor_start":
        return push({ kind: "anchor_start", next });
      case "anchor_end":
        return push({ kind: "anchor_end", next });
      case "concat": {
        let cur = next;
        for (let i = node.items.length - 1; i >= 0; i--) {
          cur = compile(node.items[i], cur);
        }
        return cur;
      }
      case "alt": {
        if (node.branches.length === 0) {
          return next;
        }
        let entry = compile(node.branches[node.branches.length - 1], next);
        for (let i = node.branches.length - 2; i >= 0; i--) {
          const branchEntry = compile(node.branches[i], next);
          entry = push({ kind: "split", out1: branchEntry, out2: entry });
        }
        return entry;
      }
      case "repeat": {
        if (node.min === 0 && !node.unbounded) {
          const innerEntry = compile(node.inner, next);
          return push({ kind: "split", out1: innerEntry, out2: next });
        }
        const splitId = push({ kind: "split", out1: 0, out2: next });
        const innerEntry = compile(node.inner, splitId);
        states[splitId] = { kind: "split", out1: innerEntry, out2: next };
        return node.min === 0 ? splitId : innerEntry;
      }
    }
  };
  const matchId = push({ kind: "match" });
  const start = compile(ast, matchId);
  return { states, start };
}

function charMatcherMatches(matcher: CharMatcher, ch: string): boolean {
  if (matcher.kind === "literal") {
    return ch === matcher.ch;
  }
  if (matcher.kind === "any_non_nl") {
    return ch !== "\n";
  }
  const cp = ch.codePointAt(0)!;
  let hit = (matcher.pictographic === true && isExtendedPictographicCp(cp)) ||
    (matcher.emoji === true && isEmojiScalarCp(cp)) ||
    (matcher.singles?.includes(cp) ?? false);
  if (!hit && matcher.ranges !== undefined) {
    for (const [lo, hi] of matcher.ranges) {
      if (cp >= lo && cp <= hi) {
        hit = true;
        break;
      }
    }
  }
  return matcher.negated ? !hit : hit;
}

function regexFindCharsReference(
  program: NfaProgram,
  chars: readonly string[],
  startOffset = 0,
): [number, number] | undefined {
  const total = chars.length;
  const numStates = program.states.length;

  let current: [number, number][] = [];
  let bestMatch: [number, number] | undefined;
  const seen = new Int32Array(numStates);
  const INF = 0x7fff_ffff;
  const stack: [number, number][] = [];

  const addState = (
    stateId: number,
    startPos: number,
    charPos: number,
    list: [number, number][],
  ): void => {
    stack.length = 0;
    stack.push([stateId, startPos]);
    while (stack.length > 0) {
      const [sid, sp] = stack.pop()!;
      if (seen[sid] <= sp) {
        continue;
      }
      seen[sid] = sp;
      const st = program.states[sid];
      if (st.kind === "split") {
        stack.push([st.out2, sp], [st.out1, sp]);
      } else if (st.kind === "anchor_start") {
        if (charPos === 0) {
          stack.push([st.next, sp]);
        }
      } else if (st.kind === "anchor_end") {
        if (charPos === total) {
          stack.push([st.next, sp]);
        }
      } else if (st.kind === "match") {
        if (
          bestMatch === undefined ||
          sp < bestMatch[0] ||
          (sp === bestMatch[0] && charPos > bestMatch[1])
        ) {
          bestMatch = [sp, charPos];
        }
      } else {
        list.push([sid, sp]);
      }
    }
  };

  for (let pos = startOffset; pos <= total; pos++) {
    if (bestMatch === undefined) {
      seen.fill(INF);
      for (const [sid, sp] of current) {
        seen[sid] = sp;
      }
      addState(program.start, pos, pos, current);
    }

    if (bestMatch !== undefined) {
      const bs = bestMatch[0];
      current = current.filter(([, sp]) => sp <= bs);
    }
    if (pos === total || (bestMatch !== undefined && current.length === 0)) {
      break;
    }
    if (current.length === 0) {
      if (pos > 0) {
        pos = total - 1;
      }
      continue;
    }

    const ch = chars[pos];
    let nextList: [number, number][] = [];
    seen.fill(INF);
    for (const [sid, sp] of current) {
      const st = program.states[sid];
      if (st.kind === "char" && charMatcherMatches(st.matcher, ch)) {
        addState(st.next, sp, pos + 1, nextList);
      }
    }
    if (bestMatch !== undefined) {
      const bs = bestMatch[0];
      nextList = nextList.filter(([, sp]) => sp <= bs);
    }
    current = nextList;
    if (bestMatch !== undefined && current.length === 0) {
      break;
    }
  }

  return bestMatch;
}

function regexMatchNfaReference(program: NfaProgram, text: string): boolean {
  const chars = Array.from(text.toWellFormed());
  return regexFindCharsReference(program, chars) !== undefined;
}

function regexExtractNfaReference(program: NfaProgram, text: string): string {
  const chars = Array.from(text.toWellFormed());
  const bestMatch = regexFindCharsReference(program, chars);
  return bestMatch !== undefined
    ? chars.slice(bestMatch[0], bestMatch[1]).join("")
    : "";
}

function regexExtractAllNfaReference(
  program: NfaProgram,
  text: string,
): string {
  const chars = Array.from(text.toWellFormed());
  const seenMatches = new Set<string>();
  const results: string[] = [];
  let offset = 0;
  while (offset <= chars.length) {
    const span = regexFindCharsReference(program, chars, offset);
    if (span === undefined) {
      break;
    }
    const [s, e] = span;
    if (e > s) {
      const matched = chars.slice(s, e).join("");
      if (!seenMatches.has(matched)) {
        seenMatches.add(matched);
        results.push(matched);
      }
      offset = e;
    } else if (s < chars.length) {
      offset = s + 1;
    } else {
      break;
    }
  }
  return results.join("\n");
}
