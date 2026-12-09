/**
 * Ahead-of-time TypeScript/JSX pattern compiler producing verified,
 * content-addressed `PlanBundle` artifacts (`GraphIr`, `TypedSSA`,
 * `RelationSchema`, `HandlerManifest`, `ViewManifest`, `UiSurfaceManifest`,
 * `RuleManifest`, `LegacyCompartmentNode`, and explicit compile-time
 * diagnostics).
 */

import { basename } from "@std/path";

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import ts from "typescript";

import type {
  AcceptScope,
  CapabilityRef,
  ColumnDescriptor,
  ColumnKind,
  CompileDiagnostic,
  ConfClassId,
  ContentDigest,
  FieldUid,
  GraphOperator,
  HandlerManifest,
  HandlerParamDescriptor,
  LegacyCompartmentNode,
  PlanBundle,
  RelationId,
  RelationSchema,
  RowMode,
  RuleManifest,
  ScalarValue,
  SkipPolicy,
  SlotId,
  SsaInstruction,
  SsaValueType,
  TypedSsaFunction,
  UiSurfaceManifest,
  ViewManifest,
} from "../types.ts";
import {
  type CallbackKind,
  classifyCallback,
  collectLocalFunctions,
  extractCallback,
  type FunctionLike,
  unwrapExpression,
} from "./census.ts";

/** Options accepted by `compilePatternSource()`. */
export interface CompilePatternOptions {
  /** Source file path relative to repository or pattern root. */
  readonly file: string;
  /** Raw TypeScript or TSX source text of the pattern module. */
  readonly sourceText: string;
  /** Optional pattern module name override (defaults to file basename). */
  readonly patternName?: string;
  /** Monotonic code epoch for `readBasis` fencing (defaults to `1`). */
  readonly pieceCodeEpoch?: number;
  /** Pinned host execution profile digest (defaults to baseline profile). */
  readonly executionProfileCid?: ContentDigest;
  /** Default principal DID used when a `Rule` omits `sponsorDid`. */
  readonly defaultSponsorDid?: string;
}

/** Default pinned execution profile CID when none is supplied. */
const DEFAULT_EXECUTION_PROFILE_CID: ContentDigest =
  "blake3:0000000000000000000000000000000000000000000000000000000000000001";

/** Default sponsor DID when a rule omits an explicit sponsor. */
const DEFAULT_SPONSOR_DID = "did:key:compiled-runtime-default";

/** Hard fuel ceiling enforced per `TypedSsaFunction` turn. */
const MAX_TURN_FUEL = 50_000;

/** Default instruction fuel budget assigned to `defineHandler()` functions. */
const DEFAULT_HANDLER_FUEL = 25_000;

/** Hard cascade depth limit for autonomous rules. */
const MAX_RULE_HOPS = 8;

/** URL-fetching JSX attribute names classified as `remote_load` sinks. */
const REMOTE_LOAD_ATTRS = new Set(["src", "href", "action", "poster"]);

/** Pattern relation/aspect constructor names. */
const RELATION_CTOR_NAMES = new Set(["Relation", "defineRelation"]);
const ASPECT_CTOR_NAMES = new Set([
  "Statement",
  "AspectDef",
  "defineAspect",
  "defineStatement",
]);

/** Common Fabric type wrappers unwrapped during `pattern<I, O>` lowering. */
const CF_TRANSPARENT_WRAPPERS = new Set([
  "Writable",
  "PerSpace",
  "PerUser",
  "ReadonlyCell",
  "Cell",
  "Default",
  "Cfc",
  "RequiresIntegrity",
  "Confidential",
  "WritePolicyAnyOf",
  "TrustedActionWrite",
]);

const CF_OWNER_PROTECTED_WRAPPERS = new Set([
  "OwnerProtectedProfileWrite",
  "WriteAuthorizedBy",
  "RepresentsCurrentUser",
  "AuthoredByCurrentUser",
]);

const CF_STATEMENT_FIELD_NAMES = new Set([
  "crossrefs",
  "reactions",
  "mentions",
  "mentioned",
]);

const CF_KNOWN_UI_TAGS = new Set([
  "cf-theme",
  "cf-screen",
  "cf-profile-badge",
  "cf-card",
  "cf-submit-input",
  "cf-message-input",
  "cf-input",
  "cf-textarea",
  "cf-button",
  "cf-avatar",
  "cf-checkbox",
]);

interface TypeFieldSpec {
  readonly name: string;
  readonly kind: ColumnKind;
  readonly nullable: boolean;
  readonly typeNode?: ts.TypeNode;
}

interface UnwrappedCfType {
  readonly innerNode: ts.TypeNode | undefined;
  readonly ownerProtected: boolean;
  readonly isStatement: boolean;
  readonly skipPolicy: SkipPolicy;
  readonly isSessionScoped: boolean;
  readonly isStream: boolean;
}

type ConstScalarValue = string | bigint | number | boolean | null;

interface OperatorMeta {
  readonly operatorId: string;
  readonly baseRelationId?: RelationId;
  readonly relationSchema?: RelationSchema;
  readonly attachedAspectIds: readonly RelationId[];
  readonly isBounded: boolean;
  readonly pendingSort?: {
    readonly orderBySlot: SlotId;
    readonly direction: "asc" | "desc";
    readonly line: number;
  };
}

interface OptionalArgSpec {
  readonly argIndex: number;
  readonly kind: SsaValueType;
}

interface SsaBinding {
  readonly reg: number;
  readonly type: SsaValueType;
  readonly relationSchema?: RelationSchema;
  readonly isSecretOrTuple?: boolean;
  readonly keyBinding?: SsaBinding;
  readonly slotName?: string;
  readonly mutable?: boolean;
  readonly argIndex?: number;
  readonly optionalArg?: OptionalArgSpec;
}

interface LoopControlFrame {
  readonly continuePatches: number[];
  readonly breakPatches: number[];
  readonly pcDepthAtLoop: number;
}

interface LowerFunctionOptions {
  readonly defaultTupleSchema?: RelationSchema;
  readonly manifestParams?: readonly HandlerParamDescriptor[];
  readonly explicitReturnType?: SsaValueType;
  readonly explicitMaxFuel?: number;
  readonly coerceReturnToBool?: boolean;
}

interface SlotBindingSpec {
  readonly holeName: string;
  readonly slotId: SlotId;
  readonly sinkClass: "display" | "remote_load" | "text_integrity";
}

interface CompanionEdgeSpec {
  readonly edgeName: string;
  readonly targetSpaceDid?: string;
  readonly subPlanOperatorId: string;
}

/**
 * Helper for `compilePatternSource()`, which converts a TypeScript type node
 * into a physical `ColumnKind` and nullability flag.
 */
function typeNodeToColumn(
  typeNode: ts.TypeNode | undefined,
): { readonly kind: ColumnKind; readonly nullable: boolean } {
  if (!typeNode) return { kind: "utf8", nullable: false };

  if (ts.isUnionTypeNode(typeNode)) {
    let nullable = false;
    const nonNull: ts.TypeNode[] = [];
    for (const member of typeNode.types) {
      if (
        member.kind === ts.SyntaxKind.NullKeyword ||
        member.kind === ts.SyntaxKind.UndefinedKeyword ||
        (ts.isLiteralTypeNode(member) &&
          member.literal.kind === ts.SyntaxKind.NullKeyword)
      ) {
        nullable = true;
      } else if (
        ts.isTypeReferenceNode(member) &&
        member.typeName.getText() === "Default"
      ) {
        nullable = true;
      } else {
        nonNull.push(member);
      }
    }
    if (nonNull.length === 1) {
      const inner = typeNodeToColumn(nonNull[0]);
      return { kind: inner.kind, nullable: nullable || inner.nullable };
    }
    return { kind: "utf8", nullable };
  }

  switch (typeNode.kind) {
    case ts.SyntaxKind.StringKeyword:
      return { kind: "utf8", nullable: false };
    case ts.SyntaxKind.BooleanKeyword:
      return { kind: "bool", nullable: false };
    case ts.SyntaxKind.BigIntKeyword:
      return { kind: "i64", nullable: false };
    case ts.SyntaxKind.NumberKeyword:
      return { kind: "f64", nullable: false };
    case ts.SyntaxKind.NullKeyword:
      return { kind: "null", nullable: true };
    default:
      break;
  }

  if (ts.isTypeReferenceNode(typeNode)) {
    const name = typeNode.typeName.getText();
    if (name === "Uint8Array" || name === "FabricBytes") {
      return { kind: "bytes", nullable: false };
    }
    if (
      name === "CapabilityRef" ||
      name === "Cap" ||
      name === "Writable" ||
      name === "Cell" ||
      name === "ReadonlyCell" ||
      name === "LunchProfileCell" ||
      name === "ProfileCell" ||
      name === "ManagerProfileCell"
    ) {
      return { kind: "cap", nullable: false };
    }
    if (
      name === "i64" ||
      name === "I64" ||
      name === "SeqNo" ||
      name === "FabricEpochNsec" ||
      name === "FabricDurationNsec"
    ) {
      return { kind: "i64", nullable: false };
    }
    if (name === "Decimal128" || name === "decimal128") {
      return { kind: "decimal128", nullable: false };
    }
    if (name === "CrdtText" || name === "crdtText") {
      return { kind: "crdtText", nullable: false };
    }
    if (
      (CF_TRANSPARENT_WRAPPERS.has(name) ||
        CF_OWNER_PROTECTED_WRAPPERS.has(name)) &&
      typeNode.typeArguments &&
      typeNode.typeArguments.length > 0
    ) {
      return typeNodeToColumn(typeNode.typeArguments[0]);
    }
  }

  return { kind: "utf8", nullable: false };
}

/**
 * Helper for `compilePatternSource()`, which maps a `ColumnKind` to the static
 * `SsaValueType` used in `TypedSSA` registers.
 */
function columnKindToSsaType(kind: ColumnKind): SsaValueType {
  switch (kind) {
    case "null":
      return "null";
    case "bool":
      return "bool";
    case "i64":
      return "i64";
    case "f64":
      return "f64";
    case "decimal128":
      return "decimal128";
    case "bytes":
      return "bytes";
    case "cap":
      return "cap_read";
    case "utf8":
    case "crdtText":
      return "utf8";
  }
}

/**
 * Helper for `compilePatternSource()`, which unwraps `expr` and returns it if
 * it is an object literal expression.
 */
function asObjectLiteral(
  expr: ts.Expression | undefined,
): ts.ObjectLiteralExpression | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  return ts.isObjectLiteralExpression(unwrapped) ? unwrapped : undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads a property value from an
 * object literal expression by property key name.
 */
function findObjectProp(
  obj: ts.ObjectLiteralExpression | undefined,
  propName: string,
): ts.Expression | undefined {
  if (!obj) return undefined;
  for (const prop of obj.properties) {
    if (
      ts.isPropertyAssignment(prop) &&
      ((ts.isIdentifier(prop.name) && prop.name.text === propName) ||
        (ts.isStringLiteral(prop.name) && prop.name.text === propName))
    ) {
      return prop.initializer;
    }
    if (ts.isShorthandPropertyAssignment(prop) && prop.name.text === propName) {
      return prop.name;
    }
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads a string literal or string
 * identifier from an expression.
 */
function readStringValue(expr: ts.Expression | undefined): string | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  if (
    ts.isStringLiteral(unwrapped) ||
    ts.isNoSubstitutionTemplateLiteral(unwrapped)
  ) {
    return unwrapped.text;
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads a numeric literal value.
 */
function readNumberValue(expr: ts.Expression | undefined): number | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  if (ts.isNumericLiteral(unwrapped)) return Number(unwrapped.text);
  if (
    ts.isPrefixUnaryExpression(unwrapped) &&
    unwrapped.operator === ts.SyntaxKind.MinusToken &&
    ts.isNumericLiteral(unwrapped.operand)
  ) {
    return -Number(unwrapped.operand.text);
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads a boolean literal value.
 */
function readBooleanValue(
  expr: ts.Expression | undefined,
): boolean | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  if (unwrapped.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (unwrapped.kind === ts.SyntaxKind.FalseKeyword) return false;
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads a string literal or
 * resolves a module-level constant string identifier.
 */
function readStringOrConst(
  expr: ts.Expression | undefined,
  constStrings?: ReadonlyMap<string, string>,
): string | undefined {
  const direct = readStringValue(expr);
  if (direct !== undefined) return direct;
  if (!expr || !constStrings) return undefined;
  const unwrapped = unwrapExpression(expr);
  if (ts.isIdentifier(unwrapped)) {
    return constStrings.get(unwrapped.text);
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which reads an array of strings from an
 * array literal or single string literal, resolving constant identifiers when
 * `constStrings` is provided.
 */
function readStringArray(
  expr: ts.Expression | undefined,
  constStrings?: ReadonlyMap<string, string>,
): string[] {
  if (!expr) return [];
  const unwrapped = unwrapExpression(expr);
  const single = readStringOrConst(unwrapped, constStrings);
  if (single !== undefined) return [single];
  if (ts.isArrayLiteralExpression(unwrapped)) {
    const out: string[] = [];
    for (const el of unwrapped.elements) {
      const s = readStringOrConst(el, constStrings);
      if (s !== undefined) out.push(s);
    }
    return out;
  }
  return [];
}

/**
 * Helper for `compilePatternSource()`, which reads a scalar literal (`null`,
 * `boolean`, `number`, `bigint`, or `string`) from an AST expression.
 */
function readScalarLiteral(
  expr: ts.Expression | undefined,
  constScalars?: ReadonlyMap<string, ConstScalarValue>,
): ConstScalarValue | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  if (
    unwrapped.kind === ts.SyntaxKind.NullKeyword ||
    (ts.isIdentifier(unwrapped) && unwrapped.text === "undefined")
  ) {
    return null;
  }
  const b = readBooleanValue(unwrapped);
  if (b !== undefined) return b;
  const s = readStringValue(unwrapped);
  if (s !== undefined) return s;
  if (ts.isBigIntLiteral(unwrapped)) {
    const raw = unwrapped.text.endsWith("n")
      ? unwrapped.text.slice(0, -1)
      : unwrapped.text;
    return BigInt(raw);
  }
  if (
    ts.isPrefixUnaryExpression(unwrapped) &&
    unwrapped.operator === ts.SyntaxKind.MinusToken &&
    ts.isBigIntLiteral(unwrapped.operand)
  ) {
    const raw = unwrapped.operand.text.endsWith("n")
      ? unwrapped.operand.text.slice(0, -1)
      : unwrapped.operand.text;
    return -BigInt(raw);
  }
  const n = readNumberValue(unwrapped);
  if (n !== undefined) return n;
  if (ts.isIdentifier(unwrapped) && constScalars?.has(unwrapped.text)) {
    return constScalars.get(unwrapped.text);
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which parses an explicit column kind
 * literal tag (`"utf8"`, `"i64"`, etc.).
 */
function parseColumnKind(raw: string | undefined): ColumnKind {
  switch (raw) {
    case "null":
    case "bool":
    case "i64":
    case "f64":
    case "decimal128":
    case "utf8":
    case "bytes":
    case "cap":
    case "crdtText":
      return raw;
    case "cap_compare":
    case "cap_read":
    case "cap_write":
    case "cap_stream":
      return "cap";
    case "string":
      return "utf8";
    case "number":
      return "f64";
    case "boolean":
      return "bool";
    case "bigint":
      return "i64";
    default:
      return "utf8";
  }
}

/**
 * Helper for `compilePatternSource()`, which parses a `TypedSSA` register type
 * tag (`"utf8"`, `"i64"`, `"cap_read"`, etc.).
 */
function parseSsaValueType(raw: string | undefined): SsaValueType {
  switch (raw) {
    case "null":
    case "bool":
    case "i64":
    case "f64":
    case "decimal128":
    case "utf8":
    case "bytes":
    case "cap_compare":
    case "cap_read":
    case "cap_write":
    case "cap_stream":
    case "tuple":
      return raw;
    case "cap":
      return "cap_read";
    case "string":
    case "crdtText":
      return "utf8";
    case "boolean":
      return "bool";
    case "bigint":
      return "i64";
    case "number":
      return "f64";
    default:
      return "utf8";
  }
}

/**
 * Helper for `compilePatternSource()`, which parses a capability right tag.
 */
function parseCapRight(raw: string | undefined): CapabilityRef["right"] {
  switch (raw) {
    case "compare":
    case "read":
    case "write":
    case "stream":
      return raw;
    default:
      return "read";
  }
}

/**
 * Helper for `compilePatternSource()`, which maps a capability right to its
 * corresponding `SsaValueType`.
 */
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

/**
 * Helper for `compilePatternSource()`, which parses an optional host system
 * binding tag on a handler parameter descriptor.
 */
function parseSystemBinding(
  raw: string | undefined,
): HandlerParamDescriptor["systemBinding"] {
  switch (raw) {
    case "callerDid":
    case "callerCap":
    case "spaceDid":
    case "nowMs":
    case "nowNsec":
    case "nowIso":
    case "eventId":
      return raw;
    default:
      return undefined;
  }
}

/**
 * Helper for `compilePatternSource()`, which checks whether `expr` unwraps to a
 * literal `null` or `undefined`.
 */
function isNullLiteralExpr(expr: ts.Expression): boolean {
  const unwrapped = unwrapExpression(expr);
  return (
    unwrapped.kind === ts.SyntaxKind.NullKeyword ||
    (ts.isIdentifier(unwrapped) && unwrapped.text === "undefined")
  );
}

/**
 * Helper for `compilePatternSource()`, which parses an error message string of
 * the form `"ERR_CODE: human message"` into `{ errorCode, message }`.
 */
function splitErrorCodeAndMessage(
  raw: string | undefined,
  fallbackCode = "HANDLER_ERROR",
): { readonly errorCode: string; readonly message: string } {
  if (!raw || raw.length === 0) {
    return { errorCode: fallbackCode, message: "Assertion failed" };
  }
  const match = /^([A-Za-z][A-Za-z0-9_.-]*)\s*:\s*(.+)$/s.exec(raw);
  if (match) {
    return { errorCode: match[1], message: match[2] };
  }
  if (/^[A-Z][A-Z0-9_]+$/.test(raw)) {
    return { errorCode: raw, message: raw };
  }
  return { errorCode: fallbackCode, message: raw };
}

/**
 * Helper for `compilePatternSource()`, which strips surrounding `/.../flags`
 * from a RegExp literal string so `regex_extract` and `regex_extract_all`
 * receive a raw NFA pattern.
 */
function stripRegexLiteral(raw: string): string {
  if (raw.startsWith("/")) {
    const lastSlash = raw.lastIndexOf("/");
    if (lastSlash > 0 && /^[gimsuvy]*$/.test(raw.slice(lastSlash + 1))) {
      return raw.slice(1, lastSlash).replaceAll("\\/", "/");
    }
  }
  return raw;
}

/**
 * Helper for `lowerFunction()`, which translates TypeScript expressions and
 * statements into verified `TypedSSA` instructions.
 */
class SsaEmitter {
  #instructions: SsaInstruction[] = [];
  #nextReg = 0;
  #scopes: Map<string, SsaBinding>[] = [new Map()];
  #readRelations = new Set<RelationId>();
  #writeRelations = new Set<RelationId>();
  #relationsByName: ReadonlyMap<string, RelationSchema>;
  #constScalars: ReadonlyMap<string, ConstScalarValue>;
  #constStrings: ReadonlyMap<string, string>;
  #localFunctions: ReadonlyMap<string, FunctionLike>;
  #capColumnSsaTypes: ReadonlyMap<string, SsaValueType>;
  #inliningFunctions = new Set<string>();
  #loopStack: LoopControlFrame[] = [];
  #loopCount = 0;
  #pcDepth = 0;
  #usedDateNow = false;
  #targetReturnType: SsaValueType | undefined;
  #coerceReturnToBool = false;
  #outputRelationSchema: RelationSchema | undefined;

  /** Constructs an instance for lowering one function body. */
  constructor(
    relationsByName: ReadonlyMap<string, RelationSchema>,
    constScalars: ReadonlyMap<string, ConstScalarValue> = new Map(),
    constStrings: ReadonlyMap<string, string> = new Map(),
    localFunctions: ReadonlyMap<string, FunctionLike> = new Map(),
    capColumnSsaTypes: ReadonlyMap<string, SsaValueType> = new Map(),
  ) {
    this.#relationsByName = relationsByName;
    this.#constScalars = constScalars;
    this.#constStrings = constStrings;
    this.#localFunctions = localFunctions;
    this.#capColumnSsaTypes = capColumnSsaTypes;
  }

  //
  // Instance members
  //

  /** Whether `Date.now()` was lowered to `event.timeSec * 1000`. */
  get usedDateNow(): boolean {
    return this.#usedDateNow;
  }

  /** Output tuple schema inferred when the function returns `makeTuple(...)`. */
  get outputRelationSchema(): RelationSchema | undefined {
    return this.#outputRelationSchema;
  }

  /** Emits a `TypedSsaFunction` from `fn` with the given `name` and `role`. */
  lowerFunction(
    fn: FunctionLike,
    name: string,
    role: "kernel" | "handler",
    options: LowerFunctionOptions = {},
  ): TypedSsaFunction {
    this.#targetReturnType = options.explicitReturnType;
    this.#coerceReturnToBool = Boolean(options.coerceReturnToBool);
    if (this.#coerceReturnToBool && this.#targetReturnType === undefined) {
      this.#targetReturnType = "bool";
    }

    const paramTypes: SsaValueType[] = [];
    if (options.manifestParams !== undefined) {
      for (const p of options.manifestParams) {
        paramTypes.push(p.kind);
      }
      this.#bindManifestParameters(fn.parameters, options.manifestParams);
    } else {
      for (let i = 0; i < fn.parameters.length; i++) {
        const param = fn.parameters[i];
        const paramType: SsaValueType = "tuple";
        paramTypes.push(paramType);
        const reg = this.#allocReg();
        this.#instructions.push({
          op: "load_arg",
          dst: reg,
          argIndex: i,
          expectedType: paramType,
        });
        this.#bindParameterPattern(
          param.name,
          reg,
          paramType,
          options.defaultTupleSchema,
          i,
        );
      }
    }

    let retBinding: SsaBinding | undefined;
    if (fn.body) {
      if (ts.isBlock(fn.body)) {
        retBinding = this.#emitBlock(fn.body);
      } else {
        retBinding = this.#emitExpr(fn.body);
      }
    }

    if (retBinding) {
      if (this.#coerceReturnToBool) {
        retBinding = this.#coerceToBool(retBinding);
      }
      if (retBinding.relationSchema && !this.#outputRelationSchema) {
        this.#outputRelationSchema = retBinding.relationSchema;
      }
    }

    const retType = this.#targetReturnType ?? retBinding?.type ?? "null";
    const hasBranchToEnd = this.#instructions.some(
      (inst) =>
        inst.op === "branch_if_not" &&
        inst.targetPc >= this.#instructions.length,
    );
    const last = this.#instructions[this.#instructions.length - 1];
    if (!last || last.op !== "ret" || hasBranchToEnd) {
      let epilogueRet = retBinding;
      if (!epilogueRet) {
        epilogueRet = this.#emitDefaultOfType(retType);
      } else if (epilogueRet.type !== retType) {
        epilogueRet = this.#coerceReturnBinding(epilogueRet, retType);
      }
      this.#emitPcPopsForReturn();
      this.#instructions.push({ op: "ret", src: epilogueRet.reg });
    }

    const maxFuel = options.explicitMaxFuel !== undefined
      ? Math.min(MAX_TURN_FUEL, Math.max(1, options.explicitMaxFuel))
      : Math.min(
        MAX_TURN_FUEL,
        Math.max(16, this.#instructions.length * 4 + this.#loopCount * 256),
      );

    return {
      name,
      role,
      paramTypes,
      returnType: retType,
      registerCount: Math.max(1, this.#nextReg),
      maxFuel,
      declaredReadRelations: Array.from(this.#readRelations).sort((a, b) =>
        a - b
      ),
      declaredWriteRelations: Array.from(this.#writeRelations).sort((a, b) =>
        a - b
      ),
      instructions: this.#instructions,
    };
  }

  #allocReg(): number {
    const reg = this.#nextReg;
    this.#nextReg += 1;
    return reg;
  }

  #lookup(name: string): SsaBinding | undefined {
    for (let i = this.#scopes.length - 1; i >= 0; i--) {
      const found = this.#scopes[i].get(name);
      if (found) return found;
    }
    return undefined;
  }

  #lookupScope(
    name: string,
  ):
    | { readonly scope: Map<string, SsaBinding>; readonly binding: SsaBinding }
    | undefined {
    for (let i = this.#scopes.length - 1; i >= 0; i--) {
      const scope = this.#scopes[i];
      const binding = scope.get(name);
      if (binding) return { scope, binding };
    }
    return undefined;
  }

  #defineVar(name: string, binding: SsaBinding): void {
    this.#scopes[this.#scopes.length - 1].set(name, binding);
  }

  /**
   * Copies `srcReg` into `targetReg` with identical `SsaValueType` while
   * preserving `srcReg`'s CFC `(conf_id, integ_id)` label sidecar.
   */
  #emitCopyToReg(targetReg: number, srcReg: number, ty: SsaValueType): void {
    const condReg = this.#allocReg();
    if (ty.startsWith("cap_")) {
      this.#instructions.push({
        op: "cap_eq",
        dst: condReg,
        lhs: srcReg,
        rhs: srcReg,
      });
    } else if (ty !== "tuple") {
      this.#instructions.push({
        op: "eq",
        dst: condReg,
        lhs: srcReg,
        rhs: srcReg,
      });
    } else {
      this.#instructions.push({
        op: "const_bool",
        dst: condReg,
        value: true,
      });
    }
    this.#instructions.push({
      op: "select",
      dst: targetReg,
      condReg,
      whenTrueReg: srcReg,
      whenFalseReg: srcReg,
    });
  }

  #bindManifestParameters(
    cbParams: ts.NodeArray<ts.ParameterDeclaration>,
    manifestParams: readonly HandlerParamDescriptor[],
  ): void {
    if (
      cbParams.length === 1 &&
      ts.isObjectBindingPattern(cbParams[0].name)
    ) {
      const pattern = cbParams[0].name;
      for (const el of pattern.elements) {
        if (!ts.isIdentifier(el.name)) continue;
        const propName = el.propertyName &&
            (ts.isIdentifier(el.propertyName) ||
              ts.isStringLiteral(el.propertyName))
          ? el.propertyName.text
          : el.name.text;
        const localName = el.name.text;
        const argIndex = manifestParams.findIndex((p) => p.name === propName);
        if (argIndex < 0) continue;
        this.#bindSingleManifestParam(
          localName,
          argIndex,
          manifestParams[argIndex],
          el.initializer,
        );
      }
      return;
    }

    for (let i = 0; i < manifestParams.length; i++) {
      const desc = manifestParams[i];
      const cbParam = cbParams[i];
      if (!cbParam || !ts.isIdentifier(cbParam.name)) continue;
      this.#bindSingleManifestParam(
        cbParam.name.text,
        i,
        desc,
        cbParam.initializer,
      );
    }
  }

  #bindSingleManifestParam(
    localName: string,
    argIndex: number,
    desc: HandlerParamDescriptor,
    defaultInitializer?: ts.Expression,
  ): void {
    if (desc.optional) {
      if (defaultInitializer) {
        const loaded = this.#emitSafeOptionalArgCoalesce(
          argIndex,
          desc.kind,
          defaultInitializer,
        );
        const mutReg = this.#allocReg();
        this.#emitCopyToReg(mutReg, loaded.reg, desc.kind);
        this.#defineVar(localName, {
          reg: mutReg,
          type: desc.kind,
          mutable: true,
        });
        return;
      }
      this.#defineVar(localName, {
        reg: -1,
        type: desc.kind,
        optionalArg: { argIndex, kind: desc.kind },
      });
      return;
    }

    const reg = this.#allocReg();
    this.#instructions.push({
      op: "load_arg",
      dst: reg,
      argIndex,
      expectedType: desc.kind,
    });
    const directRel = this.#relationsByName.get(localName);
    this.#defineVar(localName, {
      reg,
      type: desc.kind,
      relationSchema: directRel,
      argIndex,
    });
  }

  #bindParameterPattern(
    pattern: ts.BindingName,
    reg: number,
    type: SsaValueType,
    schema?: RelationSchema,
    argIndex?: number,
  ): void {
    if (ts.isIdentifier(pattern)) {
      const directRel = this.#relationsByName.get(pattern.text);
      this.#defineVar(pattern.text, {
        reg,
        type,
        relationSchema: schema ?? directRel,
        isSecretOrTuple: schema !== undefined,
        ...(argIndex !== undefined ? { argIndex } : {}),
      });
      return;
    }
    if (ts.isObjectBindingPattern(pattern)) {
      for (let i = 0; i < pattern.elements.length; i++) {
        const el = pattern.elements[i];
        const propName = el.propertyName && ts.isIdentifier(el.propertyName)
          ? el.propertyName.text
          : ts.isIdentifier(el.name)
          ? el.name.text
          : `slot_${i}`;
        const nestedRel = this.#relationsByName.get(propName);
        const slot = this.#resolveSlot(schema, propName, i);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "tuple_get",
          dst,
          tupleReg: reg,
          slotId: slot.slotId,
          expectedType: slot.ssaType,
        });
        if (ts.isIdentifier(el.name)) {
          this.#defineVar(el.name.text, {
            reg: dst,
            type: slot.ssaType,
            relationSchema: nestedRel,
            isSecretOrTuple: slot.isSecret,
            slotName: propName,
          });
        }
      }
    }
  }

  #resolveSlot(
    schema: RelationSchema | undefined,
    propName: string,
    fallbackIdx = 0,
  ): {
    readonly slotId: SlotId;
    readonly ssaType: SsaValueType;
    readonly isSecret: boolean;
  } {
    if (schema) {
      const col = schema.columns.find((c) => c.name === propName);
      if (col) {
        const capOverride = this.#capColumnSsaTypes.get(
          `${schema.relationId}:${col.slotId}`,
        );
        return {
          slotId: col.slotId,
          ssaType: capOverride ?? columnKindToSsaType(col.kind),
          isSecret: col.declaredConfId !== undefined && col.declaredConfId > 0,
        };
      }
    }
    let hash = 0;
    for (let i = 0; i < propName.length; i++) {
      hash = (hash * 31 + propName.charCodeAt(i)) & 0x7fff;
    }
    return {
      slotId: schema ? fallbackIdx : hash % 64,
      ssaType: "utf8",
      isSecret: false,
    };
  }

  #emitBlock(block: ts.Block): SsaBinding | undefined {
    this.#scopes.push(new Map());
    let lastReturn: SsaBinding | undefined;
    for (const stmt of block.statements) {
      const res = this.#emitStatement(stmt);
      if (res) lastReturn = res;
    }
    this.#scopes.pop();
    return lastReturn;
  }

  #emitPcPopsForReturn(): void {
    for (let i = 0; i < this.#pcDepth; i++) {
      this.#instructions.push({ op: "pc_pop" });
    }
  }

  #emitScalarConstant(val: ConstScalarValue): SsaBinding {
    if (val === null) return this.#emitConstNull();
    const dst = this.#allocReg();
    if (typeof val === "boolean") {
      this.#instructions.push({ op: "const_bool", dst, value: val });
      return { reg: dst, type: "bool" };
    }
    if (typeof val === "bigint") {
      this.#instructions.push({ op: "const_i64", dst, value: val });
      return { reg: dst, type: "i64" };
    }
    if (typeof val === "number") {
      if (Number.isInteger(val)) {
        this.#instructions.push({ op: "const_i64", dst, value: BigInt(val) });
        return { reg: dst, type: "i64" };
      }
      this.#instructions.push({ op: "const_f64", dst, value: val });
      return { reg: dst, type: "f64" };
    }
    this.#instructions.push({ op: "const_utf8", dst, value: val });
    return { reg: dst, type: "utf8" };
  }

  #emitDefaultOfType(ty: SsaValueType): SsaBinding {
    const dst = this.#allocReg();
    switch (ty) {
      case "bool":
        this.#instructions.push({ op: "const_bool", dst, value: false });
        return { reg: dst, type: "bool" };
      case "i64":
        this.#instructions.push({ op: "const_i64", dst, value: 0n });
        return { reg: dst, type: "i64" };
      case "f64":
        this.#instructions.push({ op: "const_f64", dst, value: 0 });
        return { reg: dst, type: "f64" };
      case "utf8":
        this.#instructions.push({ op: "const_utf8", dst, value: "" });
        return { reg: dst, type: "utf8" };
      default:
        this.#instructions.push({ op: "const_null", dst });
        return { reg: dst, type: "null" };
    }
  }

  #coerceToType(binding: SsaBinding, targetType: SsaValueType): SsaBinding {
    if (binding.type === targetType) return binding;
    if (targetType === "bool") return this.#coerceToBool(binding);
    if (targetType === "utf8") return this.#coerceToUtf8(binding);
    if (targetType === "i64" && binding.type === "utf8") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "utf8_to_i64", dst, src: binding.reg });
      return {
        reg: dst,
        type: "i64",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    return this.#emitDefaultOfType(targetType);
  }

  #coerceReturnBinding(
    binding: SsaBinding,
    targetType: SsaValueType,
  ): SsaBinding {
    return this.#coerceToType(binding, targetType);
  }

  #coerceToBool(binding: SsaBinding): SsaBinding {
    if (binding.type === "bool") return binding;
    if (binding.type === "utf8") {
      const lenReg = this.#allocReg();
      const zeroReg = this.#allocReg();
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "str_len_utf16",
        dst: lenReg,
        src: binding.reg,
      });
      this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
      this.#instructions.push({
        op: "lt_i64",
        dst,
        lhs: zeroReg,
        rhs: lenReg,
      });
      return {
        reg: dst,
        type: "bool",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    if (binding.type === "i64") {
      const zeroReg = this.#allocReg();
      const eqReg = this.#allocReg();
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
      this.#instructions.push({
        op: "eq",
        dst: eqReg,
        lhs: binding.reg,
        rhs: zeroReg,
      });
      this.#instructions.push({ op: "not_bool", dst, src: eqReg });
      return {
        reg: dst,
        type: "bool",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "const_bool",
      dst,
      value: binding.type !== "null",
    });
    return { reg: dst, type: "bool", isSecretOrTuple: binding.isSecretOrTuple };
  }

  #coerceToUtf8(binding: SsaBinding): SsaBinding {
    if (binding.type === "utf8") return binding;
    if (binding.type === "i64") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "i64_to_utf8", dst, src: binding.reg });
      return {
        reg: dst,
        type: "utf8",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    if (binding.type.startsWith("cap_")) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "cap_handle_id", dst, src: binding.reg });
      return {
        reg: dst,
        type: "utf8",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_utf8", dst, value: "" });
    return {
      reg: dst,
      type: "utf8",
      isSecretOrTuple: binding.isSecretOrTuple,
    };
  }

  #emitVariableDeclarationList(declList: ts.VariableDeclarationList): void {
    const isMutable = (declList.flags & ts.NodeFlags.Const) === 0;
    for (const decl of declList.declarations) {
      if (ts.isIdentifier(decl.name)) {
        let val: SsaBinding;
        if (decl.initializer) {
          val = this.#emitExpr(decl.initializer);
        } else if (decl.type) {
          const colSpec = typeNodeToColumn(decl.type);
          val = this.#emitDefaultOfType(columnKindToSsaType(colSpec.kind));
        } else {
          val = this.#emitConstNull();
        }
        if (isMutable) {
          const mutReg = this.#allocReg();
          this.#emitCopyToReg(mutReg, val.reg, val.type);
          this.#defineVar(decl.name.text, {
            ...val,
            reg: mutReg,
            mutable: true,
            argIndex: undefined,
            optionalArg: undefined,
          });
        } else if (val.mutable) {
          const snapReg = this.#allocReg();
          this.#emitCopyToReg(snapReg, val.reg, val.type);
          this.#defineVar(decl.name.text, {
            ...val,
            reg: snapReg,
            mutable: false,
            argIndex: undefined,
            optionalArg: undefined,
          });
        } else {
          this.#defineVar(decl.name.text, val);
        }
      } else if (ts.isObjectBindingPattern(decl.name) && decl.initializer) {
        const init = this.#emitExpr(decl.initializer);
        this.#bindParameterPattern(
          decl.name,
          init.reg,
          init.type,
          init.relationSchema,
        );
      }
    }
  }

  #emitUnconditionalJump(targetPc: number): number {
    const falseReg = this.#allocReg();
    this.#instructions.push({ op: "const_bool", dst: falseReg, value: false });
    const jumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: falseReg,
      targetPc,
    });
    return jumpIdx;
  }

  #patchJump(jumpIdx: number, targetPc: number): void {
    const inst = this.#instructions[jumpIdx];
    if (inst && inst.op === "branch_if_not") {
      this.#instructions[jumpIdx] = {
        op: "branch_if_not",
        condReg: inst.condReg,
        targetPc,
      };
    }
  }

  #emitStatement(stmt: ts.Statement): SsaBinding | undefined {
    if (ts.isReturnStatement(stmt)) {
      let val = stmt.expression
        ? this.#emitExpr(stmt.expression)
        : this.#emitConstNull();
      if (this.#coerceReturnToBool) {
        val = this.#coerceToBool(val);
      }
      if (val.relationSchema && !this.#outputRelationSchema) {
        this.#outputRelationSchema = val.relationSchema;
      }
      if (this.#targetReturnType === undefined) {
        this.#targetReturnType = val.type;
      }
      if (val.type !== this.#targetReturnType) {
        val = this.#coerceReturnBinding(val, this.#targetReturnType);
      }
      this.#emitPcPopsForReturn();
      this.#instructions.push({ op: "ret", src: val.reg });
      return val;
    }

    if (ts.isThrowStatement(stmt)) {
      this.#emitThrowStatement(stmt);
      return undefined;
    }

    if (ts.isVariableStatement(stmt)) {
      this.#emitVariableDeclarationList(stmt.declarationList);
      return undefined;
    }

    if (ts.isExpressionStatement(stmt)) {
      this.#emitExpr(stmt.expression);
      return undefined;
    }

    if (ts.isIfStatement(stmt)) {
      return this.#emitIfStatement(stmt);
    }

    if (ts.isWhileStatement(stmt)) {
      this.#emitWhileStatement(stmt);
      return undefined;
    }

    if (ts.isForStatement(stmt)) {
      this.#emitForStatement(stmt);
      return undefined;
    }

    if (ts.isForOfStatement(stmt)) {
      this.#emitForOfStatement(stmt);
      return undefined;
    }

    if (ts.isDoStatement(stmt)) {
      this.#emitDoStatement(stmt);
      return undefined;
    }

    if (ts.isBreakStatement(stmt)) {
      const top = this.#loopStack[this.#loopStack.length - 1];
      if (top) {
        for (let i = top.pcDepthAtLoop; i < this.#pcDepth; i++) {
          this.#instructions.push({ op: "pc_pop" });
        }
        top.breakPatches.push(this.#emitUnconditionalJump(0));
      }
      return undefined;
    }

    if (ts.isContinueStatement(stmt)) {
      const top = this.#loopStack[this.#loopStack.length - 1];
      if (top) {
        for (let i = top.pcDepthAtLoop; i < this.#pcDepth; i++) {
          this.#instructions.push({ op: "pc_pop" });
        }
        top.continuePatches.push(this.#emitUnconditionalJump(0));
      }
      return undefined;
    }

    if (ts.isBlock(stmt)) {
      return this.#emitBlock(stmt);
    }

    return undefined;
  }

  #emitThrowStatement(stmt: ts.ThrowStatement): void {
    const raw = unwrapExpression(stmt.expression);
    let rawMsg: string | undefined;
    if (
      (ts.isNewExpression(raw) || ts.isCallExpression(raw)) &&
      raw.arguments &&
      raw.arguments.length > 0
    ) {
      rawMsg = readStringOrConst(raw.arguments[0], this.#constStrings);
      if (
        raw.arguments.length >= 2 &&
        rawMsg !== undefined &&
        !rawMsg.includes(":")
      ) {
        const second = readStringOrConst(raw.arguments[1], this.#constStrings);
        if (second !== undefined) {
          const falseReg = this.#allocReg();
          this.#instructions.push({
            op: "const_bool",
            dst: falseReg,
            value: false,
          });
          this.#instructions.push({
            op: "assert_true",
            condReg: falseReg,
            errorCode: rawMsg,
            message: second,
          });
          return;
        }
      }
    } else {
      rawMsg = readStringOrConst(raw, this.#constStrings);
    }
    const { errorCode, message } = splitErrorCodeAndMessage(rawMsg);
    const falseReg = this.#allocReg();
    this.#instructions.push({
      op: "const_bool",
      dst: falseReg,
      value: false,
    });
    this.#instructions.push({
      op: "assert_true",
      condReg: falseReg,
      errorCode,
      message,
    });
  }

  #emitWhileStatement(stmt: ts.WhileStatement): void {
    this.#loopCount += 1;
    const headerPc = this.#instructions.length;
    const cond = this.#coerceToBool(this.#emitExpr(stmt.expression));
    const exitJumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    const frame: LoopControlFrame = {
      continuePatches: [],
      breakPatches: [],
      pcDepthAtLoop: this.#pcDepth,
    };
    this.#loopStack.push(frame);
    this.#scopes.push(new Map());
    this.#emitStatement(stmt.statement);
    this.#scopes.pop();
    this.#loopStack.pop();

    for (const cIdx of frame.continuePatches) {
      this.#patchJump(cIdx, headerPc);
    }
    this.#emitUnconditionalJump(headerPc);

    const exitPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitPc);
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPc);
    }
  }

  #emitForStatement(stmt: ts.ForStatement): void {
    this.#loopCount += 1;
    this.#scopes.push(new Map());
    if (stmt.initializer) {
      if (ts.isVariableDeclarationList(stmt.initializer)) {
        this.#emitVariableDeclarationList(stmt.initializer);
      } else {
        this.#emitExpr(stmt.initializer);
      }
    }

    const headerPc = this.#instructions.length;
    let exitJumpIdx: number | undefined;
    if (stmt.condition) {
      const cond = this.#coerceToBool(this.#emitExpr(stmt.condition));
      exitJumpIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: cond.reg,
        targetPc: 0,
      });
    }

    const frame: LoopControlFrame = {
      continuePatches: [],
      breakPatches: [],
      pcDepthAtLoop: this.#pcDepth,
    };
    this.#loopStack.push(frame);
    this.#scopes.push(new Map());
    this.#emitStatement(stmt.statement);
    this.#scopes.pop();
    this.#loopStack.pop();

    const updatePc = this.#instructions.length;
    for (const cIdx of frame.continuePatches) {
      this.#patchJump(cIdx, updatePc);
    }
    if (stmt.incrementor) {
      this.#emitExpr(stmt.incrementor);
    }
    this.#emitUnconditionalJump(headerPc);

    const exitPc = this.#instructions.length;
    if (exitJumpIdx !== undefined) {
      this.#patchJump(exitJumpIdx, exitPc);
    }
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPc);
    }
    this.#scopes.pop();
  }

  #emitForOfStatement(stmt: ts.ForOfStatement): void {
    this.#loopCount += 1;
    const expr = unwrapExpression(stmt.expression);
    let sep = "\n";
    let srcBinding: SsaBinding;
    if (
      ts.isCallExpression(expr) &&
      ts.isPropertyAccessExpression(expr.expression) &&
      expr.expression.name.text === "split"
    ) {
      srcBinding = this.#coerceToUtf8(
        this.#emitExpr(expr.expression.expression),
      );
      sep = readStringOrConst(expr.arguments[0], this.#constStrings) || "\n";
    } else {
      srcBinding = this.#coerceToUtf8(this.#emitExpr(expr));
    }

    const countReg = this.#allocReg();
    this.#instructions.push({
      op: "str_split_count",
      dst: countReg,
      src: srcBinding.reg,
      sep,
    });

    const zeroReg = this.#allocReg();
    this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
    const idxReg = this.#allocReg();
    this.#emitCopyToReg(idxReg, zeroReg, "i64");

    const headerPc = this.#instructions.length;
    const condReg = this.#allocReg();
    this.#instructions.push({
      op: "lt_i64",
      dst: condReg,
      lhs: idxReg,
      rhs: countReg,
    });
    const exitJumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg,
      targetPc: 0,
    });

    const elemReg = this.#allocReg();
    this.#instructions.push({
      op: "str_split_at",
      dst: elemReg,
      src: srcBinding.reg,
      sep,
      indexReg: idxReg,
    });

    this.#scopes.push(new Map());
    if (ts.isVariableDeclarationList(stmt.initializer)) {
      const decl = stmt.initializer.declarations[0];
      if (decl && ts.isIdentifier(decl.name)) {
        this.#defineVar(decl.name.text, {
          reg: elemReg,
          type: "utf8",
          isSecretOrTuple: srcBinding.isSecretOrTuple,
        });
      }
    }

    const frame: LoopControlFrame = {
      continuePatches: [],
      breakPatches: [],
      pcDepthAtLoop: this.#pcDepth,
    };
    this.#loopStack.push(frame);
    this.#emitStatement(stmt.statement);
    this.#loopStack.pop();
    this.#scopes.pop();

    const updatePc = this.#instructions.length;
    for (const cIdx of frame.continuePatches) {
      this.#patchJump(cIdx, updatePc);
    }
    const oneReg = this.#allocReg();
    this.#instructions.push({ op: "const_i64", dst: oneReg, value: 1n });
    const nextIdxReg = this.#allocReg();
    this.#instructions.push({
      op: "add_i64",
      dst: nextIdxReg,
      lhs: idxReg,
      rhs: oneReg,
    });
    this.#emitCopyToReg(idxReg, nextIdxReg, "i64");
    this.#emitUnconditionalJump(headerPc);

    const exitPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitPc);
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPc);
    }
  }

  #emitDoStatement(stmt: ts.DoStatement): void {
    this.#loopCount += 1;
    const bodyStartPc = this.#instructions.length;
    const frame: LoopControlFrame = {
      continuePatches: [],
      breakPatches: [],
      pcDepthAtLoop: this.#pcDepth,
    };
    this.#loopStack.push(frame);
    this.#scopes.push(new Map());
    this.#emitStatement(stmt.statement);
    this.#scopes.pop();
    this.#loopStack.pop();

    const condPc = this.#instructions.length;
    for (const cIdx of frame.continuePatches) {
      this.#patchJump(cIdx, condPc);
    }
    const cond = this.#coerceToBool(this.#emitExpr(stmt.expression));
    const exitJumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });
    this.#emitUnconditionalJump(bodyStartPc);

    const exitPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitPc);
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPc);
    }
  }

  #emitIfStatement(stmt: ts.IfStatement): SsaBinding | undefined {
    const rawCond = this.#emitExpr(stmt.expression);
    const cond = this.#coerceToBool(rawCond);
    const usePcPush = Boolean(cond.isSecretOrTuple);
    if (usePcPush) {
      this.#instructions.push({ op: "pc_push", condReg: cond.reg });
      this.#pcDepth += 1;
    }

    const branchIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    this.#scopes.push(new Map());
    this.#emitStatement(stmt.thenStatement);
    const thenEndedInRet = this.#instructions.length > 0 &&
      this.#instructions[this.#instructions.length - 1].op === "ret";
    this.#scopes.pop();

    let elseEndedInRet = false;
    if (stmt.elseStatement) {
      let skipElseIdx: number | undefined;
      if (!thenEndedInRet) {
        skipElseIdx = this.#emitUnconditionalJump(0);
      }

      const elseStartPc = this.#instructions.length;
      this.#patchJump(branchIdx, elseStartPc);

      this.#scopes.push(new Map());
      this.#emitStatement(stmt.elseStatement);
      elseEndedInRet = this.#instructions.length > 0 &&
        this.#instructions[this.#instructions.length - 1].op === "ret";
      this.#scopes.pop();

      if (skipElseIdx !== undefined) {
        this.#patchJump(skipElseIdx, this.#instructions.length);
      }
    } else {
      this.#patchJump(branchIdx, this.#instructions.length);
    }

    if (usePcPush) {
      this.#pcDepth -= 1;
      if (!stmt.elseStatement || !thenEndedInRet || !elseEndedInRet) {
        this.#instructions.push({ op: "pc_pop" });
      }
    }

    return undefined;
  }

  #emitConstNull(): SsaBinding {
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_null", dst });
    return { reg: dst, type: "null" };
  }

  #emitIsNullCheck(targetExpr: ts.Expression | undefined): SsaBinding {
    if (!targetExpr) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_bool", dst, value: true });
      return { reg: dst, type: "bool" };
    }
    const target = unwrapExpression(targetExpr);
    if (isNullLiteralExpr(target)) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_bool", dst, value: true });
      return { reg: dst, type: "bool" };
    }
    if (ts.isIdentifier(target)) {
      const bound = this.#lookup(target.text);
      if (bound?.optionalArg !== undefined) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "arg_is_null",
          dst,
          argIndex: bound.optionalArg.argIndex,
        });
        return { reg: dst, type: "bool" };
      }
      if (bound?.argIndex !== undefined) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "arg_is_null",
          dst,
          argIndex: bound.argIndex,
        });
        return { reg: dst, type: "bool" };
      }
    }
    if (ts.isPropertyAccessExpression(target)) {
      const obj = this.#emitExpr(target.expression);
      if (obj.type === "tuple") {
        const slot = this.#resolveSlot(obj.relationSchema, target.name.text);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "tuple_slot_is_null",
          dst,
          tupleReg: obj.reg,
          slotId: slot.slotId,
        });
        return {
          reg: dst,
          type: "bool",
          isSecretOrTuple: true,
        };
      }
    }
    const evaluated = this.#emitExpr(target);
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "const_bool",
      dst,
      value: evaluated.type === "null",
    });
    return {
      reg: dst,
      type: "bool",
      isSecretOrTuple: evaluated.isSecretOrTuple,
    };
  }

  #emitSafeOptionalArgCoalesce(
    argIndex: number,
    kind: SsaValueType,
    fallbackExpr: ts.Expression,
  ): SsaBinding {
    const nullReg = this.#allocReg();
    this.#instructions.push({ op: "arg_is_null", dst: nullReg, argIndex });
    const resReg = this.#allocReg();
    const branchToLoadIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: nullReg,
      targetPc: 0,
    });

    const fallback = this.#coerceToType(this.#emitExpr(fallbackExpr), kind);
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: nullReg,
      whenTrueReg: fallback.reg,
      whenFalseReg: fallback.reg,
    });
    const skipLoadIdx = this.#emitUnconditionalJump(0);

    const loadPc = this.#instructions.length;
    this.#patchJump(branchToLoadIdx, loadPc);
    const loadedReg = this.#allocReg();
    this.#instructions.push({
      op: "load_arg",
      dst: loadedReg,
      argIndex,
      expectedType: kind,
    });
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: nullReg,
      whenTrueReg: loadedReg,
      whenFalseReg: loadedReg,
    });

    this.#patchJump(skipLoadIdx, this.#instructions.length);
    return {
      reg: resReg,
      type: kind,
      isSecretOrTuple: fallback.isSecretOrTuple,
    };
  }

  #emitSafeTupleSlotCoalesce(
    tupleObj: SsaBinding,
    propName: string,
    fallbackExpr: ts.Expression,
  ): SsaBinding {
    const slot = this.#resolveSlot(tupleObj.relationSchema, propName);
    const nullReg = this.#allocReg();
    this.#instructions.push({
      op: "tuple_slot_is_null",
      dst: nullReg,
      tupleReg: tupleObj.reg,
      slotId: slot.slotId,
    });
    const resReg = this.#allocReg();
    const branchToLoadIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: nullReg,
      targetPc: 0,
    });

    const fallback = this.#coerceToType(
      this.#emitExpr(fallbackExpr),
      slot.ssaType,
    );
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: nullReg,
      whenTrueReg: fallback.reg,
      whenFalseReg: fallback.reg,
    });
    const skipLoadIdx = this.#emitUnconditionalJump(0);

    const loadPc = this.#instructions.length;
    this.#patchJump(branchToLoadIdx, loadPc);
    const loadedReg = this.#allocReg();
    this.#instructions.push({
      op: "tuple_get",
      dst: loadedReg,
      tupleReg: tupleObj.reg,
      slotId: slot.slotId,
      expectedType: slot.ssaType,
    });
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: nullReg,
      whenTrueReg: loadedReg,
      whenFalseReg: loadedReg,
    });

    this.#patchJump(skipLoadIdx, this.#instructions.length);
    return {
      reg: resReg,
      type: slot.ssaType,
      isSecretOrTuple: true,
    };
  }

  #emitExpr(rawExpr: ts.Expression): SsaBinding {
    const expr = unwrapExpression(rawExpr);

    if (
      expr.kind === ts.SyntaxKind.NullKeyword ||
      (ts.isIdentifier(expr) && expr.text === "undefined")
    ) {
      return this.#emitConstNull();
    }
    if (expr.kind === ts.SyntaxKind.TrueKeyword) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_bool", dst, value: true });
      return { reg: dst, type: "bool" };
    }
    if (expr.kind === ts.SyntaxKind.FalseKeyword) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_bool", dst, value: false });
      return { reg: dst, type: "bool" };
    }
    if (ts.isBigIntLiteral(expr)) {
      const dst = this.#allocReg();
      const raw = expr.text.endsWith("n") ? expr.text.slice(0, -1) : expr.text;
      this.#instructions.push({ op: "const_i64", dst, value: BigInt(raw) });
      return { reg: dst, type: "i64" };
    }
    if (ts.isNumericLiteral(expr)) {
      const dst = this.#allocReg();
      const num = Number(expr.text);
      if (Number.isInteger(num) && !expr.text.includes(".")) {
        this.#instructions.push({ op: "const_i64", dst, value: BigInt(num) });
        return { reg: dst, type: "i64" };
      }
      this.#instructions.push({ op: "const_f64", dst, value: num });
      return { reg: dst, type: "f64" };
    }
    if (
      ts.isStringLiteral(expr) ||
      ts.isNoSubstitutionTemplateLiteral(expr)
    ) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_utf8", dst, value: expr.text });
      return { reg: dst, type: "utf8" };
    }
    if (ts.isRegularExpressionLiteral(expr)) {
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "const_utf8",
        dst,
        value: stripRegexLiteral(expr.text),
      });
      return { reg: dst, type: "utf8" };
    }
    if (ts.isTemplateExpression(expr)) {
      return this.#emitTemplateExpr(expr);
    }
    if (ts.isIdentifier(expr)) {
      const bound = this.#lookup(expr.text);
      if (bound) {
        if (bound.optionalArg !== undefined) {
          const dst = this.#allocReg();
          this.#instructions.push({
            op: "load_arg",
            dst,
            argIndex: bound.optionalArg.argIndex,
            expectedType: bound.optionalArg.kind,
          });
          return {
            reg: dst,
            type: bound.optionalArg.kind,
          };
        }
        return bound;
      }
      const rel = this.#relationsByName.get(expr.text);
      if (rel) {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "const_utf8", dst, value: rel.name });
        return { reg: dst, type: "utf8", relationSchema: rel };
      }
      if (this.#constScalars.has(expr.text)) {
        return this.#emitScalarConstant(this.#constScalars.get(expr.text)!);
      }
      return this.#emitConstNull();
    }
    if (ts.isPropertyAccessExpression(expr)) {
      return this.#emitPropertyAccess(expr);
    }
    if (ts.isPrefixUnaryExpression(expr)) {
      return this.#emitPrefixUnary(expr);
    }
    if (ts.isPostfixUnaryExpression(expr)) {
      return this.#emitPostfixUnary(expr);
    }
    if (ts.isBinaryExpression(expr)) {
      return this.#emitBinary(expr);
    }
    if (ts.isConditionalExpression(expr)) {
      return this.#emitConditionalExpr(expr);
    }
    if (ts.isCallExpression(expr)) {
      return this.#emitCall(expr);
    }
    if (ts.isObjectLiteralExpression(expr)) {
      let last: SsaBinding | undefined;
      for (const prop of expr.properties) {
        if (ts.isPropertyAssignment(prop)) {
          last = this.#emitExpr(prop.initializer);
        } else if (ts.isShorthandPropertyAssignment(prop)) {
          last = this.#emitExpr(prop.name);
        }
      }
      return last ?? this.#emitConstNull();
    }

    return this.#emitConstNull();
  }

  #emitConditionalExpr(expr: ts.ConditionalExpression): SsaBinding {
    const cond = this.#coerceToBool(this.#emitExpr(expr.condition));
    const resReg = this.#allocReg();
    const branchToElseIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    const whenTrue = this.#emitExpr(expr.whenTrue);
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: cond.reg,
      whenTrueReg: whenTrue.reg,
      whenFalseReg: whenTrue.reg,
    });
    const skipElseIdx = this.#emitUnconditionalJump(0);

    const elsePc = this.#instructions.length;
    this.#patchJump(branchToElseIdx, elsePc);

    let whenFalse = this.#emitExpr(expr.whenFalse);
    if (whenFalse.type !== whenTrue.type) {
      whenFalse = this.#coerceToType(whenFalse, whenTrue.type);
    }
    this.#instructions.push({
      op: "select",
      dst: resReg,
      condReg: cond.reg,
      whenTrueReg: whenFalse.reg,
      whenFalseReg: whenFalse.reg,
    });

    this.#patchJump(skipElseIdx, this.#instructions.length);
    return {
      reg: resReg,
      type: whenTrue.type,
      relationSchema: whenTrue.relationSchema ?? whenFalse.relationSchema,
      isSecretOrTuple: Boolean(
        cond.isSecretOrTuple ||
          whenTrue.isSecretOrTuple ||
          whenFalse.isSecretOrTuple,
      ),
    };
  }

  #emitTemplateExpr(expr: ts.TemplateExpression): SsaBinding {
    let accReg = this.#allocReg();
    this.#instructions.push({
      op: "const_utf8",
      dst: accReg,
      value: expr.head.text,
    });
    let isSecret = false;
    for (const span of expr.templateSpans) {
      const rawVal = this.#emitExpr(span.expression);
      const val = this.#coerceToUtf8(rawVal);
      isSecret = isSecret || Boolean(rawVal.isSecretOrTuple);
      const concatDst = this.#allocReg();
      this.#instructions.push({
        op: "str_concat",
        dst: concatDst,
        lhs: accReg,
        rhs: val.reg,
      });
      accReg = concatDst;
      if (span.literal.text.length > 0) {
        const tailReg = this.#allocReg();
        this.#instructions.push({
          op: "const_utf8",
          dst: tailReg,
          value: span.literal.text,
        });
        const tailConcat = this.#allocReg();
        this.#instructions.push({
          op: "str_concat",
          dst: tailConcat,
          lhs: accReg,
          rhs: tailReg,
        });
        accReg = tailConcat;
      }
    }
    return { reg: accReg, type: "utf8", isSecretOrTuple: isSecret };
  }

  #emitPropertyAccess(expr: ts.PropertyAccessExpression): SsaBinding {
    const obj = this.#emitExpr(expr.expression);
    const propName = expr.name.text;
    const directRel = this.#relationsByName.get(propName);
    if (propName === "length" && obj.type === "utf8") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "str_len_utf16", dst, src: obj.reg });
      return { reg: dst, type: "i64", isSecretOrTuple: obj.isSecretOrTuple };
    }
    if (obj.type.startsWith("cap_")) {
      if (propName === "handleId") {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "cap_handle_id", dst, src: obj.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: obj.isSecretOrTuple };
      }
      if (propName === "targetSpaceDid" || propName === "targetSpace") {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "cap_target_space", dst, src: obj.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: obj.isSecretOrTuple };
      }
    }
    if (obj.type !== "tuple") {
      if (directRel) {
        return {
          reg: obj.reg,
          type: obj.type,
          relationSchema: directRel,
          isSecretOrTuple: obj.isSecretOrTuple,
          slotName: propName,
        };
      }
      return this.#emitDefaultOfType("utf8");
    }
    const slot = this.#resolveSlot(obj.relationSchema, propName);
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "tuple_get",
      dst,
      tupleReg: obj.reg,
      slotId: slot.slotId,
      expectedType: slot.ssaType,
    });
    return {
      reg: dst,
      type: slot.ssaType,
      relationSchema: directRel,
      isSecretOrTuple: Boolean(obj.isSecretOrTuple) || slot.isSecret ||
        obj.type === "tuple",
      slotName: propName,
    };
  }

  #emitIncrementVar(
    varName: string,
    delta: 1 | -1,
    returnPrevious: boolean,
  ): SsaBinding {
    const entry = this.#lookupScope(varName);
    if (!entry || entry.binding.reg < 0) return this.#emitConstZeroI64();
    const { scope, binding } = entry;
    let prevReg = binding.reg;
    if (returnPrevious) {
      prevReg = this.#allocReg();
      this.#emitCopyToReg(prevReg, binding.reg, binding.type);
    }

    if (binding.type === "f64") {
      const stepReg = this.#allocReg();
      this.#instructions.push({
        op: "const_f64",
        dst: stepReg,
        value: delta === 1 ? 1 : -1,
      });
      const nextReg = this.#allocReg();
      this.#instructions.push({
        op: "add_f64",
        dst: nextReg,
        lhs: binding.reg,
        rhs: stepReg,
      });
      this.#emitCopyToReg(binding.reg, nextReg, "f64");
      scope.set(varName, { ...binding });
      return {
        ...binding,
        reg: returnPrevious ? prevReg : nextReg,
        mutable: false,
      };
    }

    const oneReg = this.#allocReg();
    this.#instructions.push({ op: "const_i64", dst: oneReg, value: 1n });
    const nextReg = this.#allocReg();
    this.#instructions.push({
      op: delta === 1 ? "add_i64" : "sub_i64",
      dst: nextReg,
      lhs: binding.reg,
      rhs: oneReg,
    });
    this.#emitCopyToReg(binding.reg, nextReg, "i64");
    scope.set(varName, { ...binding });
    return {
      ...binding,
      reg: returnPrevious ? prevReg : nextReg,
      mutable: false,
    };
  }

  #emitPostfixUnary(expr: ts.PostfixUnaryExpression): SsaBinding {
    const target = unwrapExpression(expr.operand);
    if (
      ts.isIdentifier(target) &&
      (expr.operator === ts.SyntaxKind.PlusPlusToken ||
        expr.operator === ts.SyntaxKind.MinusMinusToken)
    ) {
      return this.#emitIncrementVar(
        target.text,
        expr.operator === ts.SyntaxKind.PlusPlusToken ? 1 : -1,
        true,
      );
    }
    return this.#emitExpr(expr.operand);
  }

  #emitPrefixUnary(expr: ts.PrefixUnaryExpression): SsaBinding {
    const target = unwrapExpression(expr.operand);
    if (
      ts.isIdentifier(target) &&
      (expr.operator === ts.SyntaxKind.PlusPlusToken ||
        expr.operator === ts.SyntaxKind.MinusMinusToken)
    ) {
      return this.#emitIncrementVar(
        target.text,
        expr.operator === ts.SyntaxKind.PlusPlusToken ? 1 : -1,
        false,
      );
    }
    if (expr.operator === ts.SyntaxKind.MinusToken) {
      if (ts.isBigIntLiteral(target)) {
        const dst = this.#allocReg();
        const raw = target.text.endsWith("n")
          ? target.text.slice(0, -1)
          : target.text;
        this.#instructions.push({ op: "const_i64", dst, value: -BigInt(raw) });
        return { reg: dst, type: "i64" };
      }
      if (
        ts.isNumericLiteral(target) &&
        Number.isInteger(Number(target.text)) &&
        !target.text.includes(".")
      ) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_i64",
          dst,
          value: -BigInt(Number(target.text)),
        });
        return { reg: dst, type: "i64" };
      }
    }

    const operand = this.#emitExpr(expr.operand);
    if (expr.operator === ts.SyntaxKind.ExclamationToken) {
      const boolOp = this.#coerceToBool(operand);
      const dst = this.#allocReg();
      this.#instructions.push({ op: "not_bool", dst, src: boolOp.reg });
      return {
        reg: dst,
        type: "bool",
        isSecretOrTuple: operand.isSecretOrTuple,
      };
    }
    if (expr.operator === ts.SyntaxKind.MinusToken) {
      const zeroReg = this.#allocReg();
      const dst = this.#allocReg();
      if (operand.type === "i64") {
        this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
        this.#instructions.push({
          op: "sub_i64",
          dst,
          lhs: zeroReg,
          rhs: operand.reg,
        });
        return {
          reg: dst,
          type: "i64",
          isSecretOrTuple: operand.isSecretOrTuple,
        };
      }
      const fOperand = operand.type === "f64"
        ? operand
        : this.#emitDefaultOfType("f64");
      this.#instructions.push({ op: "const_f64", dst: zeroReg, value: 0 });
      this.#instructions.push({
        op: "sub_f64",
        dst,
        lhs: zeroReg,
        rhs: fOperand.reg,
      });
      return {
        reg: dst,
        type: "f64",
        isSecretOrTuple: operand.isSecretOrTuple,
      };
    }
    return operand;
  }

  #assignToExistingVar(varName: string, newVal: SsaBinding): SsaBinding {
    const existing = this.#lookupScope(varName);
    if (!existing || existing.binding.reg < 0) {
      this.#defineVar(varName, newVal);
      return newVal;
    }
    const { scope, binding } = existing;
    const coerced = this.#coerceToType(newVal, binding.type);
    this.#emitCopyToReg(binding.reg, coerced.reg, binding.type);
    const updated: SsaBinding = {
      ...binding,
      relationSchema: coerced.relationSchema ?? binding.relationSchema,
      isSecretOrTuple: Boolean(
        binding.isSecretOrTuple || coerced.isSecretOrTuple,
      ),
      keyBinding: coerced.keyBinding ?? binding.keyBinding,
      slotName: coerced.slotName ?? binding.slotName,
    };
    scope.set(varName, updated);
    return updated;
  }

  #emitBinary(expr: ts.BinaryExpression): SsaBinding {
    const op = expr.operatorToken.kind;
    const leftUnwrapped = unwrapExpression(expr.left);
    const rightUnwrapped = unwrapExpression(expr.right);

    if (op === ts.SyntaxKind.EqualsToken && ts.isIdentifier(leftUnwrapped)) {
      const rhs = this.#emitExpr(expr.right);
      return this.#assignToExistingVar(leftUnwrapped.text, rhs);
    }

    if (
      (op === ts.SyntaxKind.PlusEqualsToken ||
        op === ts.SyntaxKind.MinusEqualsToken ||
        op === ts.SyntaxKind.AsteriskEqualsToken ||
        op === ts.SyntaxKind.SlashEqualsToken) &&
      ts.isIdentifier(leftUnwrapped)
    ) {
      const cur = this.#emitExpr(leftUnwrapped);
      const rhs = this.#emitExpr(expr.right);
      const secret = Boolean(cur.isSecretOrTuple || rhs.isSecretOrTuple);
      let computed: SsaBinding;
      if (op === ts.SyntaxKind.PlusEqualsToken && cur.type === "utf8") {
        const rStr = this.#coerceToUtf8(rhs);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_concat",
          dst,
          lhs: cur.reg,
          rhs: rStr.reg,
        });
        computed = { reg: dst, type: "utf8", isSecretOrTuple: secret };
      } else {
        const isInt = cur.type === "i64";
        const opRight = isInt
          ? (rhs.type === "i64" ? rhs : this.#coerceToType(rhs, "i64"))
          : (rhs.type === "f64" ? rhs : this.#emitDefaultOfType("f64"));
        const opLeft = isInt
          ? cur
          : (cur.type === "f64" ? cur : this.#emitDefaultOfType("f64"));
        const opCode = op === ts.SyntaxKind.PlusEqualsToken
          ? (isInt ? "add_i64" : "add_f64")
          : op === ts.SyntaxKind.MinusEqualsToken
          ? (isInt ? "sub_i64" : "sub_f64")
          : op === ts.SyntaxKind.AsteriskEqualsToken
          ? (isInt ? "mul_i64" : "mul_f64")
          : (isInt ? "div_i64" : "div_f64");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: opCode,
          dst,
          lhs: opLeft.reg,
          rhs: opRight.reg,
        });
        computed = {
          reg: dst,
          type: isInt ? "i64" : "f64",
          isSecretOrTuple: secret,
        };
      }
      return this.#assignToExistingVar(leftUnwrapped.text, computed);
    }

    if (
      op === ts.SyntaxKind.EqualsEqualsEqualsToken ||
      op === ts.SyntaxKind.EqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsToken
    ) {
      const isNeg = op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
        op === ts.SyntaxKind.ExclamationEqualsToken;
      const leftIsNull = isNullLiteralExpr(leftUnwrapped);
      const rightIsNull = isNullLiteralExpr(rightUnwrapped);
      if (leftIsNull || rightIsNull) {
        const check = leftIsNull && rightIsNull
          ? this.#emitIsNullCheck(undefined)
          : this.#emitIsNullCheck(leftIsNull ? rightUnwrapped : leftUnwrapped);
        if (!isNeg) return check;
        const dst = this.#allocReg();
        this.#instructions.push({ op: "not_bool", dst, src: check.reg });
        return {
          reg: dst,
          type: "bool",
          isSecretOrTuple: check.isSecretOrTuple,
        };
      }
    }

    if (op === ts.SyntaxKind.QuestionQuestionToken) {
      if (ts.isIdentifier(leftUnwrapped)) {
        const bound = this.#lookup(leftUnwrapped.text);
        if (bound?.optionalArg !== undefined) {
          return this.#emitSafeOptionalArgCoalesce(
            bound.optionalArg.argIndex,
            bound.optionalArg.kind,
            expr.right,
          );
        }
      }
      if (ts.isPropertyAccessExpression(leftUnwrapped)) {
        const obj = this.#emitExpr(leftUnwrapped.expression);
        if (obj.type === "tuple") {
          return this.#emitSafeTupleSlotCoalesce(
            obj,
            leftUnwrapped.name.text,
            expr.right,
          );
        }
      }
      const lhs = this.#emitExpr(expr.left);
      if (lhs.type === "null") {
        return this.#emitExpr(expr.right);
      }
      return lhs;
    }

    if (op === ts.SyntaxKind.AmpersandAmpersandToken) {
      const lBool = this.#coerceToBool(this.#emitExpr(expr.left));
      const resReg = this.#allocReg();
      this.#emitCopyToReg(resReg, lBool.reg, "bool");
      const skipRhsIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: lBool.reg,
        targetPc: 0,
      });

      const rBool = this.#coerceToBool(this.#emitExpr(expr.right));
      const joinedReg = this.#allocReg();
      this.#instructions.push({
        op: "and_bool",
        dst: joinedReg,
        lhs: lBool.reg,
        rhs: rBool.reg,
      });
      this.#emitCopyToReg(resReg, joinedReg, "bool");
      this.#patchJump(skipRhsIdx, this.#instructions.length);
      return {
        reg: resReg,
        type: "bool",
        isSecretOrTuple: Boolean(
          lBool.isSecretOrTuple || rBool.isSecretOrTuple,
        ),
      };
    }

    if (op === ts.SyntaxKind.BarBarToken) {
      const lhs = this.#emitExpr(expr.left);
      if (lhs.type === "bool") {
        const resReg = this.#allocReg();
        this.#emitCopyToReg(resReg, lhs.reg, "bool");
        const notLReg = this.#allocReg();
        this.#instructions.push({ op: "not_bool", dst: notLReg, src: lhs.reg });
        const skipRhsIdx = this.#instructions.length;
        this.#instructions.push({
          op: "branch_if_not",
          condReg: notLReg,
          targetPc: 0,
        });

        const rBool = this.#coerceToBool(this.#emitExpr(expr.right));
        const joinedReg = this.#allocReg();
        this.#instructions.push({
          op: "or_bool",
          dst: joinedReg,
          lhs: lhs.reg,
          rhs: rBool.reg,
        });
        this.#emitCopyToReg(resReg, joinedReg, "bool");
        this.#patchJump(skipRhsIdx, this.#instructions.length);
        return {
          reg: resReg,
          type: "bool",
          isSecretOrTuple: Boolean(
            lhs.isSecretOrTuple || rBool.isSecretOrTuple,
          ),
        };
      }
      if (lhs.type === "null") {
        return this.#emitExpr(expr.right);
      }
      const cond = this.#coerceToBool(lhs);
      const resReg = this.#allocReg();
      this.#emitCopyToReg(resReg, lhs.reg, lhs.type);
      const notCondReg = this.#allocReg();
      this.#instructions.push({
        op: "not_bool",
        dst: notCondReg,
        src: cond.reg,
      });
      const skipRhsIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: notCondReg,
        targetPc: 0,
      });

      const rhs = this.#coerceToType(this.#emitExpr(expr.right), lhs.type);
      this.#instructions.push({
        op: "select",
        dst: resReg,
        condReg: cond.reg,
        whenTrueReg: lhs.reg,
        whenFalseReg: rhs.reg,
      });
      this.#patchJump(skipRhsIdx, this.#instructions.length);
      return {
        reg: resReg,
        type: lhs.type,
        isSecretOrTuple: Boolean(lhs.isSecretOrTuple || rhs.isSecretOrTuple),
      };
    }

    const lhs = this.#emitExpr(expr.left);
    const rhs = this.#emitExpr(expr.right);
    const secret = Boolean(lhs.isSecretOrTuple || rhs.isSecretOrTuple);

    if (op === ts.SyntaxKind.PlusToken) {
      if (lhs.type === "utf8" || rhs.type === "utf8") {
        const lStr = this.#coerceToUtf8(lhs);
        const rStr = this.#coerceToUtf8(rhs);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_concat",
          dst,
          lhs: lStr.reg,
          rhs: rStr.reg,
        });
        return { reg: dst, type: "utf8", isSecretOrTuple: secret };
      }
      const isInt = lhs.type === "i64" && rhs.type === "i64";
      const opLeft = isInt
        ? lhs
        : (lhs.type === "f64" ? lhs : this.#emitDefaultOfType("f64"));
      const opRight = isInt
        ? rhs
        : (rhs.type === "f64" ? rhs : this.#emitDefaultOfType("f64"));
      const dst = this.#allocReg();
      this.#instructions.push({
        op: isInt ? "add_i64" : "add_f64",
        dst,
        lhs: opLeft.reg,
        rhs: opRight.reg,
      });
      return {
        reg: dst,
        type: isInt ? "i64" : "f64",
        isSecretOrTuple: secret,
      };
    }

    if (
      op === ts.SyntaxKind.MinusToken ||
      op === ts.SyntaxKind.AsteriskToken ||
      op === ts.SyntaxKind.SlashToken
    ) {
      const isInt = lhs.type === "i64" && rhs.type === "i64";
      const opLeft = isInt
        ? lhs
        : (lhs.type === "f64" ? lhs : this.#emitDefaultOfType("f64"));
      const opRight = isInt
        ? rhs
        : (rhs.type === "f64" ? rhs : this.#emitDefaultOfType("f64"));
      const opCode = op === ts.SyntaxKind.MinusToken
        ? (isInt ? "sub_i64" : "sub_f64")
        : op === ts.SyntaxKind.AsteriskToken
        ? (isInt ? "mul_i64" : "mul_f64")
        : (isInt ? "div_i64" : "div_f64");
      const dst = this.#allocReg();
      this.#instructions.push({
        op: opCode,
        dst,
        lhs: opLeft.reg,
        rhs: opRight.reg,
      });
      return {
        reg: dst,
        type: isInt ? "i64" : "f64",
        isSecretOrTuple: secret,
      };
    }

    if (
      op === ts.SyntaxKind.EqualsEqualsEqualsToken ||
      op === ts.SyntaxKind.EqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsToken
    ) {
      const isNeg = op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
        op === ts.SyntaxKind.ExclamationEqualsToken;
      const isCap = lhs.type.startsWith("cap_") && rhs.type.startsWith("cap_");
      let eqResult: SsaBinding;
      if (isCap) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "cap_eq",
          dst,
          lhs: lhs.reg,
          rhs: rhs.reg,
        });
        eqResult = { reg: dst, type: "bool", isSecretOrTuple: secret };
      } else if (
        lhs.type === rhs.type &&
        lhs.type !== "tuple" &&
        !lhs.type.startsWith("cap_")
      ) {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "eq", dst, lhs: lhs.reg, rhs: rhs.reg });
        eqResult = { reg: dst, type: "bool", isSecretOrTuple: secret };
      } else {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_bool",
          dst,
          value: lhs.type === rhs.type,
        });
        eqResult = { reg: dst, type: "bool", isSecretOrTuple: secret };
      }
      if (isNeg) {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "not_bool", dst, src: eqResult.reg });
        return { reg: dst, type: "bool", isSecretOrTuple: secret };
      }
      return eqResult;
    }

    if (
      op === ts.SyntaxKind.LessThanToken ||
      op === ts.SyntaxKind.LessThanEqualsToken ||
      op === ts.SyntaxKind.GreaterThanToken ||
      op === ts.SyntaxKind.GreaterThanEqualsToken
    ) {
      const lInt = lhs.type === "i64" ? lhs : this.#emitDefaultOfType("i64");
      const rInt = rhs.type === "i64" ? rhs : this.#emitDefaultOfType("i64");
      const dst = this.#allocReg();
      const useLe = op === ts.SyntaxKind.LessThanEqualsToken ||
        op === ts.SyntaxKind.GreaterThanEqualsToken;
      const flip = op === ts.SyntaxKind.GreaterThanToken ||
        op === ts.SyntaxKind.GreaterThanEqualsToken;
      this.#instructions.push({
        op: useLe ? "le_i64" : "lt_i64",
        dst,
        lhs: flip ? rInt.reg : lInt.reg,
        rhs: flip ? lInt.reg : rInt.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }

    return lhs;
  }

  #emitTransactionalCounterAlloc(
    counterKey: string,
    fallbackRel?: RelationSchema,
  ): SsaBinding {
    let counterRel = this.#relationsByName.get("counters") ??
      this.#relationsByName.get("seq_counters") ??
      fallbackRel;
    if (counterRel === undefined) {
      for (const candidate of this.#relationsByName.values()) {
        if (candidate.tableKind === "relation") {
          counterRel = candidate;
          break;
        }
      }
    }
    const relationId = counterRel?.relationId ?? 1;
    const targetMaxConfId = counterRel?.sharedPartitionMaxExistenceConfId ?? 0;
    const i64Col = counterRel?.columns.find((c) => c.kind === "i64");
    const pkCol = counterRel?.columns.find((c) =>
      counterRel.primaryKeyFieldUids.includes(c.fieldUid) && c.kind === "utf8"
    );
    const counterSlotId = i64Col ? i64Col.slotId : 1;
    const keySlotId = pkCol && pkCol.slotId !== counterSlotId
      ? pkCol.slotId
      : undefined;

    this.#readRelations.add(relationId);
    this.#writeRelations.add(relationId);

    const keyReg = this.#allocReg();
    const tupleReg = this.#allocReg();
    const curValReg = this.#allocReg();
    const oneReg = this.#allocReg();
    const nextValReg = this.#allocReg();

    this.#instructions.push({
      op: "const_utf8",
      dst: keyReg,
      value: counterKey,
    });
    this.#instructions.push({
      op: "read_tuple",
      dst: tupleReg,
      relationId,
      keyReg,
    });
    this.#instructions.push({
      op: "tuple_get",
      dst: curValReg,
      tupleReg,
      slotId: counterSlotId,
      expectedType: "i64",
    });
    this.#instructions.push({
      op: "const_i64",
      dst: oneReg,
      value: 1n,
    });
    this.#instructions.push({
      op: "add_i64",
      dst: nextValReg,
      lhs: curValReg,
      rhs: oneReg,
    });
    this.#instructions.push({
      op: "write_tuple",
      relationId,
      keyReg,
      slotValues: keySlotId !== undefined
        ? [
          { slotId: keySlotId, reg: keyReg },
          { slotId: counterSlotId, reg: nextValReg },
        ]
        : [{ slotId: counterSlotId, reg: nextValReg }],
      targetMaxConfId,
    });
    return { reg: nextValReg, type: "i64" };
  }

  #readRegexPatternArg(
    arg: ts.Expression | undefined,
    fallback = ".*",
  ): string {
    if (!arg) return fallback;
    const unwrapped = unwrapExpression(arg);
    if (ts.isRegularExpressionLiteral(unwrapped)) {
      return stripRegexLiteral(unwrapped.text);
    }
    const str = readStringOrConst(unwrapped, this.#constStrings);
    return str !== undefined ? stripRegexLiteral(str) : fallback;
  }

  #resolveRelationExpr(
    arg: ts.Expression | undefined,
  ): RelationSchema | undefined {
    if (!arg) return undefined;
    const unwrapped = unwrapExpression(arg);
    if (ts.isIdentifier(unwrapped)) {
      return this.#relationsByName.get(unwrapped.text);
    }
    const name = readStringOrConst(unwrapped, this.#constStrings);
    return name !== undefined ? this.#relationsByName.get(name) : undefined;
  }

  #tryInlineLocalFunction(
    fnName: string,
    args: ts.NodeArray<ts.Expression>,
  ): SsaBinding | undefined {
    if (this.#inliningFunctions.has(fnName)) return undefined;
    const fn = this.#localFunctions.get(fnName);
    if (!fn || !fn.body) return undefined;

    if (ts.isBlock(fn.body)) {
      let nestedReturn = false;
      const checkNestedReturn = (node: ts.Node): void => {
        if (nestedReturn) return;
        if (
          node !== fn.body &&
          (ts.isArrowFunction(node) ||
            ts.isFunctionExpression(node) ||
            ts.isFunctionDeclaration(node))
        ) {
          return;
        }
        if (ts.isReturnStatement(node)) {
          const stmts = (fn.body as ts.Block).statements;
          if (stmts[stmts.length - 1] !== node) {
            nestedReturn = true;
          }
          return;
        }
        ts.forEachChild(node, checkNestedReturn);
      };
      checkNestedReturn(fn.body);
      if (nestedReturn) return undefined;
    }

    const argBindings = args.map((a) => this.#emitExpr(a));
    this.#inliningFunctions.add(fnName);
    this.#scopes.push(new Map());
    for (let i = 0; i < fn.parameters.length; i++) {
      const p = fn.parameters[i];
      const val = argBindings[i] ??
        (p.initializer ? this.#emitExpr(p.initializer) : this.#emitConstNull());
      if (ts.isIdentifier(p.name)) {
        const mutReg = this.#allocReg();
        this.#emitCopyToReg(mutReg, val.reg, val.type);
        this.#defineVar(p.name.text, { ...val, reg: mutReg, mutable: true });
      }
    }

    let result: SsaBinding | undefined;
    if (!ts.isBlock(fn.body)) {
      result = this.#emitExpr(fn.body);
    } else {
      for (let i = 0; i < fn.body.statements.length; i++) {
        const s = fn.body.statements[i];
        if (
          i === fn.body.statements.length - 1 &&
          ts.isReturnStatement(s)
        ) {
          result = s.expression
            ? this.#emitExpr(s.expression)
            : this.#emitConstNull();
        } else {
          this.#emitStatement(s);
        }
      }
    }
    this.#scopes.pop();
    this.#inliningFunctions.delete(fnName);
    return result ?? this.#emitConstNull();
  }

  #emitCall(expr: ts.CallExpression): SsaBinding {
    if (ts.isIdentifier(expr.expression)) {
      const fnName = expr.expression.text;
      if (fnName === "isNull" || fnName === "isNullOrUndefined") {
        return this.#emitIsNullCheck(expr.arguments[0]);
      }
      if (fnName === "assert" && expr.arguments.length >= 1) {
        const cond = this.#coerceToBool(this.#emitExpr(expr.arguments[0]));
        let errorCode = "ASSERTION_FAILED";
        let message = "Assertion failed";
        if (expr.arguments.length >= 3) {
          errorCode =
            readStringOrConst(expr.arguments[1], this.#constStrings) ??
              "ASSERTION_FAILED";
          message = readStringOrConst(expr.arguments[2], this.#constStrings) ??
            errorCode;
        } else if (expr.arguments.length === 2) {
          const raw = readStringOrConst(expr.arguments[1], this.#constStrings);
          const split = splitErrorCodeAndMessage(raw, "ASSERTION_FAILED");
          errorCode = split.errorCode;
          message = split.message;
        }
        this.#instructions.push({
          op: "assert_true",
          condReg: cond.reg,
          errorCode,
          message,
        });
        return this.#emitConstNull();
      }
      if (fnName === "allocateSeq" || fnName === "nextSeq") {
        const key = readStringOrConst(expr.arguments[0], this.#constStrings) ??
          "default";
        return this.#emitTransactionalCounterAlloc(key);
      }
      if (fnName === "seededRand") {
        const tag = readStringOrConst(expr.arguments[0], this.#constStrings) ??
          "default";
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "seeded_rand_u64",
          dst,
          domainTag: tag,
        });
        return { reg: dst, type: "i64" };
      }
      if (fnName === "mintCap" && expr.arguments.length >= 1) {
        const targetSpace = this.#coerceToUtf8(
          this.#emitExpr(expr.arguments[0]),
        );
        const domainTag =
          readStringOrConst(expr.arguments[1], this.#constStrings) ?? "entity";
        const right = parseCapRight(
          readStringOrConst(expr.arguments[2], this.#constStrings),
        );
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "mint_cap",
          dst,
          targetSpaceReg: targetSpace.reg,
          domainTag,
          right,
        });
        return {
          reg: dst,
          type: capRightToSsaType(right),
          isSecretOrTuple: targetSpace.isSecretOrTuple,
        };
      }
      if (fnName === "capHandleId" && expr.arguments.length >= 1) {
        const src = this.#emitExpr(expr.arguments[0]);
        const dst = this.#allocReg();
        this.#instructions.push({ op: "cap_handle_id", dst, src: src.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "capTargetSpace" && expr.arguments.length >= 1) {
        const src = this.#emitExpr(expr.arguments[0]);
        const dst = this.#allocReg();
        this.#instructions.push({ op: "cap_target_space", dst, src: src.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (
        (fnName === "capEq" || fnName === "equals") &&
        expr.arguments.length >= 2
      ) {
        const lhs = this.#emitExpr(expr.arguments[0]);
        const rhs = this.#emitExpr(expr.arguments[1]);
        const secret = Boolean(lhs.isSecretOrTuple || rhs.isSecretOrTuple);
        if (lhs.type.startsWith("cap_") && rhs.type.startsWith("cap_")) {
          const dst = this.#allocReg();
          this.#instructions.push({
            op: "cap_eq",
            dst,
            lhs: lhs.reg,
            rhs: rhs.reg,
          });
          return { reg: dst, type: "bool", isSecretOrTuple: secret };
        }
        if (lhs.type === rhs.type && lhs.type !== "tuple") {
          const dst = this.#allocReg();
          this.#instructions.push({
            op: "eq",
            dst,
            lhs: lhs.reg,
            rhs: rhs.reg,
          });
          return { reg: dst, type: "bool", isSecretOrTuple: secret };
        }
        const dst = this.#allocReg();
        this.#instructions.push({ op: "const_bool", dst, value: false });
        return { reg: dst, type: "bool", isSecretOrTuple: secret };
      }
      if (fnName === "capNarrow" && expr.arguments.length >= 2) {
        const src = this.#emitExpr(expr.arguments[0]);
        const target =
          readStringOrConst(expr.arguments[1], this.#constStrings) === "compare"
            ? "compare"
            : "read";
        if (src.type.startsWith("cap_")) {
          const dst = this.#allocReg();
          this.#instructions.push({
            op: "cap_narrow",
            dst,
            src: src.reg,
            targetRight: target,
          });
          return {
            reg: dst,
            type: target === "compare" ? "cap_compare" : "cap_read",
            isSecretOrTuple: src.isSecretOrTuple,
          };
        }
        return src;
      }
      if (fnName === "strTrim" && expr.arguments.length >= 1) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({ op: "str_trim", dst, src: src.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strToLower" && expr.arguments.length >= 1) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({ op: "str_to_lower", dst, src: src.reg });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strLen" && expr.arguments.length >= 1) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({ op: "str_len_utf16", dst, src: src.reg });
        return { reg: dst, type: "i64", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strSlice" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        return this.#emitUtf16Slice(src, expr.arguments[1], expr.arguments[2]);
      }
      if (
        (fnName === "i64ToUtf8" || fnName === "String") &&
        expr.arguments.length >= 1
      ) {
        return this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
      }
      if (
        (fnName === "utf8ToI64" ||
          fnName === "parseI64" ||
          fnName === "BigInt") &&
        expr.arguments.length >= 1
      ) {
        const arg = this.#emitExpr(expr.arguments[0]);
        if (arg.type === "i64") return arg;
        const src = this.#coerceToUtf8(arg);
        const dst = this.#allocReg();
        this.#instructions.push({ op: "utf8_to_i64", dst, src: src.reg });
        return { reg: dst, type: "i64", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "regexExtract" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const pattern = this.#readRegexPatternArg(expr.arguments[1], ".*");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_extract",
          dst,
          src: src.reg,
          pattern,
        });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "regexExtractAll" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const pattern = this.#readRegexPatternArg(expr.arguments[1], ".*");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_extract_all",
          dst,
          src: src.reg,
          pattern,
        });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strSplitCount" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const sep = readStringOrConst(expr.arguments[1], this.#constStrings) ||
          "\n";
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_split_count",
          dst,
          src: src.reg,
          sep,
        });
        return { reg: dst, type: "i64", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strSplitAt" && expr.arguments.length >= 3) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const sep = readStringOrConst(expr.arguments[1], this.#constStrings) ||
          "\n";
        const rawIdx = this.#emitExpr(expr.arguments[2]);
        const idx = rawIdx.type === "i64"
          ? rawIdx
          : this.#coerceToType(rawIdx, "i64");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_split_at",
          dst,
          src: src.reg,
          sep,
          indexReg: idx.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: Boolean(
            src.isSecretOrTuple || idx.isSecretOrTuple,
          ),
        };
      }
      if (fnName === "isSingleEmoji" && expr.arguments.length >= 1) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({ op: "is_single_emoji", dst, src: src.reg });
        return { reg: dst, type: "bool", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "makeTuple" && expr.arguments.length >= 3) {
        const rel = this.#resolveRelationExpr(expr.arguments[0]) ??
          this.#relationsByName.values().next().value;
        const key = this.#coerceToUtf8(this.#emitExpr(expr.arguments[1]));
        const slotValues = rel
          ? this.#buildTupleSlotValues(rel, expr.arguments[2], key)
          : [];
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "make_tuple",
          dst,
          relationId: rel?.relationId ?? 1,
          keyReg: key.reg,
          slotValues,
        });
        return {
          reg: dst,
          type: "tuple",
          relationSchema: rel,
          isSecretOrTuple: true,
          keyBinding: key,
        };
      }
      if (fnName === "stageOutbox" && expr.arguments.length >= 4) {
        const sinkName =
          readStringOrConst(expr.arguments[0], this.#constStrings) ?? "https";
        const dest = this.#coerceToUtf8(this.#emitExpr(expr.arguments[1]));
        const payload = this.#coerceToUtf8(this.#emitExpr(expr.arguments[2]));
        const idem = this.#coerceToUtf8(this.#emitExpr(expr.arguments[3]));
        const targetMaxConfId = readNumberValue(expr.arguments[4]) ?? 0;
        this.#instructions.push({
          op: "stage_outbox",
          sinkName,
          destinationReg: dest.reg,
          payloadReg: payload.reg,
          idempotencyKeyReg: idem.reg,
          targetMaxConfId,
        });
        return this.#emitConstNull();
      }
      const inlined = this.#tryInlineLocalFunction(fnName, expr.arguments);
      if (inlined) return inlined;
    }

    if (ts.isPropertyAccessExpression(expr.expression)) {
      const method = expr.expression.name.text;
      const recvExpr = unwrapExpression(expr.expression.expression);

      if (
        ts.isIdentifier(recvExpr) &&
        recvExpr.text === "Date" &&
        method === "now"
      ) {
        this.#usedDateNow = true;
        const evBinding = this.#lookup("ev") ?? this.#lookup("event");
        let secReg: number;
        const timeCol = evBinding?.relationSchema?.columns.find((c) =>
          c.name === "timeSec"
        );
        if (evBinding && evBinding.type === "tuple" && timeCol) {
          secReg = this.#allocReg();
          this.#instructions.push({
            op: "tuple_get",
            dst: secReg,
            tupleReg: evBinding.reg,
            slotId: timeCol.slotId,
            expectedType: "i64",
          });
        } else {
          secReg = this.#allocReg();
          this.#instructions.push({
            op: "const_i64",
            dst: secReg,
            value: 1_765_000_000n,
          });
        }
        const scaleReg = this.#allocReg();
        this.#instructions.push({
          op: "const_i64",
          dst: scaleReg,
          value: 1000n,
        });
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "mul_i64",
          dst,
          lhs: secReg,
          rhs: scaleReg,
        });
        return { reg: dst, type: "i64" };
      }

      if (ts.isIdentifier(recvExpr)) {
        const rel = this.#relationsByName.get(recvExpr.text);
        if (rel) {
          return this.#emitRelationCall(rel, method, expr.arguments);
        }
      }

      const recv = this.#emitExpr(recvExpr);
      if (method === "trim") {
        const strRecv = this.#coerceToUtf8(recv);
        const dst = this.#allocReg();
        this.#instructions.push({ op: "str_trim", dst, src: strRecv.reg });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: recv.isSecretOrTuple,
        };
      }
      if (method === "toLowerCase") {
        const strRecv = this.#coerceToUtf8(recv);
        const dst = this.#allocReg();
        this.#instructions.push({ op: "str_to_lower", dst, src: strRecv.reg });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: recv.isSecretOrTuple,
        };
      }
      if (method === "toString" && expr.arguments.length === 0) {
        return this.#coerceToUtf8(recv);
      }
      if (
        (method === "slice" || method === "substring") &&
        recv.type === "utf8"
      ) {
        return this.#emitUtf16Slice(
          recv,
          expr.arguments[0],
          expr.arguments[1],
        );
      }
      if (
        method === "startsWith" &&
        recv.type === "utf8" &&
        expr.arguments[0]
      ) {
        const prefix = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const zeroReg = this.#allocReg();
        this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
        const lenReg = this.#allocReg();
        this.#instructions.push({
          op: "str_len_utf16",
          dst: lenReg,
          src: prefix.reg,
        });
        const headReg = this.#allocReg();
        this.#instructions.push({
          op: "str_slice_utf16",
          dst: headReg,
          src: recv.reg,
          start: zeroReg,
          end: lenReg,
        });
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "eq",
          dst,
          lhs: headReg,
          rhs: prefix.reg,
        });
        return {
          reg: dst,
          type: "bool",
          isSecretOrTuple: Boolean(
            recv.isSecretOrTuple || prefix.isSecretOrTuple,
          ),
        };
      }
      if (
        (method === "match" || method === "matchAll" || method === "exec") &&
        expr.arguments[0]
      ) {
        const srcExpr = method === "exec"
          ? this.#emitExpr(expr.arguments[0])
          : recv;
        const patExpr = method === "exec"
          ? expr.expression.expression
          : expr.arguments[0];
        const strSrc = this.#coerceToUtf8(srcExpr);
        const pat = this.#readRegexPatternArg(patExpr, "@top/[0-9]+");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: method === "matchAll" ? "regex_extract_all" : "regex_extract",
          dst,
          src: strSrc.reg,
          pattern: pat,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: strSrc.isSecretOrTuple,
        };
      }
      if (method === "elementById" || method === "key") {
        const targetRel = recv.relationSchema ??
          (recv.slotName
            ? this.#relationsByName.get(recv.slotName)
            : undefined) ??
          this.#relationsByName.values().next().value;
        const keyArg = expr.arguments[0]
          ? this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]))
          : this.#emitDefaultOfType("utf8");
        return {
          reg: recv.reg,
          type: recv.type,
          relationSchema: targetRel,
          isSecretOrTuple: recv.isSecretOrTuple,
          keyBinding: keyArg,
          slotName: method === "key"
            ? (readStringOrConst(expr.arguments[0], this.#constStrings) ??
              recv.slotName)
            : recv.slotName,
        };
      }
      if (method === "resolveAsCell") {
        return recv;
      }
      if (
        method === "has" ||
        method === "get" ||
        method === "read" ||
        method === "set" ||
        method === "push" ||
        method === "addUnique" ||
        method === "update" ||
        method === "delete" ||
        method === "remove" ||
        method === "removeByValue"
      ) {
        const targetRel = recv.relationSchema ??
          (recv.slotName
            ? this.#relationsByName.get(recv.slotName)
            : undefined) ??
          this.#relationsByName.values().next().value;
        if (targetRel) {
          return this.#emitRelationCall(
            targetRel,
            method,
            expr.arguments,
            recv.keyBinding,
          );
        }
      }
    }

    return this.#emitConstNull();
  }

  #emitUtf16Slice(
    src: SsaBinding,
    startArg: ts.Expression | undefined,
    endArg: ts.Expression | undefined,
  ): SsaBinding {
    const startRaw = startArg
      ? this.#emitExpr(startArg)
      : this.#emitConstZeroI64();
    const start = startRaw.type === "i64" ? startRaw : this.#emitConstZeroI64();
    let endReg: number;
    let endSecret = false;
    if (endArg) {
      const endRaw = this.#emitExpr(endArg);
      const end = endRaw.type === "i64" ? endRaw : this.#emitConstZeroI64();
      endReg = end.reg;
      endSecret = Boolean(end.isSecretOrTuple);
    } else {
      endReg = this.#allocReg();
      this.#instructions.push({
        op: "str_len_utf16",
        dst: endReg,
        src: src.reg,
      });
    }
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "str_slice_utf16",
      dst,
      src: src.reg,
      start: start.reg,
      end: endReg,
    });
    return {
      reg: dst,
      type: "utf8",
      isSecretOrTuple: Boolean(
        src.isSecretOrTuple || start.isSecretOrTuple || endSecret,
      ),
    };
  }

  #emitConstZeroI64(): SsaBinding {
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_i64", dst, value: 0n });
    return { reg: dst, type: "i64" };
  }

  #emitExprForColumn(
    rawExpr: ts.Expression,
    col: ColumnDescriptor | undefined,
  ): SsaBinding {
    const unwrapped = unwrapExpression(rawExpr);
    if (isNullLiteralExpr(unwrapped)) {
      return this.#emitConstNull();
    }
    if (col?.kind === "f64") {
      if (ts.isNumericLiteral(unwrapped)) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_f64",
          dst,
          value: Number(unwrapped.text),
        });
        return { reg: dst, type: "f64" };
      }
      if (
        ts.isPrefixUnaryExpression(unwrapped) &&
        unwrapped.operator === ts.SyntaxKind.MinusToken &&
        ts.isNumericLiteral(unwrapped.operand)
      ) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_f64",
          dst,
          value: -Number(unwrapped.operand.text),
        });
        return { reg: dst, type: "f64" };
      }
    }
    const val = this.#emitExpr(unwrapped);
    if (val.type === "tuple") {
      return this.#emitDefaultOfType(
        col ? columnKindToSsaType(col.kind) : "utf8",
      );
    }
    return val;
  }

  #emitColumnDefault(col: ColumnDescriptor): number {
    if (col.defaultValue !== undefined) {
      if (col.defaultValue === null) {
        return this.#emitConstNull().reg;
      }
      if (typeof col.defaultValue === "boolean") {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_bool",
          dst,
          value: col.defaultValue,
        });
        return dst;
      }
      if (typeof col.defaultValue === "bigint") {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_i64",
          dst,
          value: col.defaultValue,
        });
        return dst;
      }
      if (typeof col.defaultValue === "number") {
        const dst = this.#allocReg();
        if (col.kind === "i64") {
          this.#instructions.push({
            op: "const_i64",
            dst,
            value: BigInt(Math.trunc(col.defaultValue)),
          });
        } else {
          this.#instructions.push({
            op: "const_f64",
            dst,
            value: col.defaultValue,
          });
        }
        return dst;
      }
      if (typeof col.defaultValue === "string") {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "const_utf8",
          dst,
          value: col.defaultValue,
        });
        return dst;
      }
    }
    if (col.nullable || col.kind === "cap" || col.kind === "null") {
      return this.#emitConstNull().reg;
    }
    return this.#emitDefaultOfType(columnKindToSsaType(col.kind)).reg;
  }

  #buildTupleSlotValues(
    rel: RelationSchema,
    payloadExpr: ts.Expression | undefined,
    key: SsaBinding,
    seqKeyReg?: number,
  ): readonly { readonly slotId: SlotId; readonly reg: number }[] {
    const bySlot = new Map<SlotId, number>();
    let spreadTuple: SsaBinding | undefined;

    if (payloadExpr) {
      const unwrapped = unwrapExpression(payloadExpr);
      if (ts.isObjectLiteralExpression(unwrapped)) {
        for (const prop of unwrapped.properties) {
          if (ts.isSpreadAssignment(prop)) {
            const sp = this.#emitExpr(prop.expression);
            if (sp.type === "tuple") {
              spreadTuple = sp;
            }
          } else if (
            ts.isPropertyAssignment(prop) &&
            (ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name))
          ) {
            const propName = prop.name.text;
            const col = rel.columns.find((c) => c.name === propName);
            const val = this.#emitExprForColumn(prop.initializer, col);
            bySlot.set(col ? col.slotId : bySlot.size, val.reg);
          } else if (ts.isShorthandPropertyAssignment(prop)) {
            const col = rel.columns.find((c) => c.name === prop.name.text);
            const val = this.#emitExprForColumn(prop.name, col);
            bySlot.set(col ? col.slotId : bySlot.size, val.reg);
          }
        }
      } else {
        const val = this.#emitExpr(unwrapped);
        const safeVal = val.type === "tuple"
          ? this.#emitDefaultOfType("utf8")
          : val;
        if (
          rel.columns.length === 2 &&
          rel.columns[0].name === "id" &&
          rel.primaryKeyFieldUids.includes(rel.columns[0].fieldUid)
        ) {
          bySlot.set(0, key.reg);
          bySlot.set(1, safeVal.reg);
        } else {
          bySlot.set(0, safeVal.reg);
        }
      }
    }

    if (seqKeyReg !== undefined && bySlot.size === 0) {
      bySlot.set(0, seqKeyReg);
    }

    const singlePkUid = rel.primaryKeyFieldUids.length === 1
      ? rel.primaryKeyFieldUids[0]
      : undefined;
    let sharedNullReg: number | undefined;
    const getNullReg = (): number => {
      if (sharedNullReg === undefined) {
        sharedNullReg = this.#emitConstNull().reg;
      }
      return sharedNullReg;
    };

    for (const col of rel.columns) {
      if (bySlot.has(col.slotId)) continue;
      if (spreadTuple && !col.nullable) {
        const capOverride = this.#capColumnSsaTypes.get(
          `${rel.relationId}:${col.slotId}`,
        );
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "tuple_get",
          dst,
          tupleReg: spreadTuple.reg,
          slotId: col.slotId,
          expectedType: capOverride ?? columnKindToSsaType(col.kind),
        });
        bySlot.set(col.slotId, dst);
      } else if (singlePkUid === col.fieldUid && col.kind === "utf8") {
        bySlot.set(col.slotId, key.reg);
      } else if (
        col.defaultValue === undefined &&
        (col.nullable || col.kind === "cap" || col.kind === "null")
      ) {
        bySlot.set(col.slotId, getNullReg());
      } else {
        bySlot.set(col.slotId, this.#emitColumnDefault(col));
      }
    }

    return Array.from(bySlot.entries())
      .sort((a, b) => a[0] - b[0])
      .map(([slotId, reg]) => ({ slotId, reg }));
  }

  #emitRelationCall(
    rel: RelationSchema,
    method: string,
    args: ts.NodeArray<ts.Expression>,
    boundKey?: SsaBinding,
  ): SsaBinding {
    if (method === "has") {
      this.#readRelations.add(rel.relationId);
      const rawKey = args[0]
        ? this.#emitExpr(args[0])
        : (boundKey ?? this.#emitDefaultOfType("utf8"));
      const key = this.#coerceToUtf8(rawKey);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "tuple_exists",
        dst,
        relationId: rel.relationId,
        keyReg: key.reg,
      });
      return {
        reg: dst,
        type: "bool",
        isSecretOrTuple: Boolean(key.isSecretOrTuple) ||
          rel.sharedPartitionMaxExistenceConfId > 0,
      };
    }

    if (method === "get" || method === "read") {
      this.#readRelations.add(rel.relationId);
      const rawKey = args[0]
        ? this.#emitExpr(args[0])
        : (boundKey ?? this.#emitDefaultOfType("utf8"));
      const key = this.#coerceToUtf8(rawKey);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "read_tuple",
        dst,
        relationId: rel.relationId,
        keyReg: key.reg,
      });
      return {
        reg: dst,
        type: "tuple",
        relationSchema: rel,
        isSecretOrTuple: true,
        keyBinding: key,
      };
    }

    if (method === "set" && args.length === 1 && isNullLiteralExpr(args[0])) {
      this.#writeRelations.add(rel.relationId);
      const key = this.#coerceToUtf8(
        boundKey ?? this.#emitDefaultOfType("utf8"),
      );
      this.#instructions.push({
        op: "delete_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        targetMaxConfId: rel.sharedPartitionMaxExistenceConfId,
      });
      return this.#emitConstNull();
    }

    if (
      method === "insert" ||
      method === "set" ||
      method === "put" ||
      method === "upsert" ||
      method === "update" ||
      method === "push" ||
      method === "addUnique"
    ) {
      this.#writeRelations.add(rel.relationId);
      const hasExplicitKey = args.length >= 2 &&
        !ts.isObjectLiteralExpression(unwrapExpression(args[0]));
      let seqKeyReg: number | undefined;
      if ((method === "push" || method === "addUnique") && !hasExplicitKey) {
        const firstArg = args[0] ? unwrapExpression(args[0]) : undefined;
        const hasObjectKey = firstArg !== undefined &&
          ts.isObjectLiteralExpression(firstArg) &&
          findObjectProp(
              firstArg,
              rel.columns.find((c) =>
                rel.primaryKeyFieldUids.includes(c.fieldUid)
              )?.name ?? "id",
            ) !== undefined;
        if (!hasObjectKey && boundKey === undefined) {
          seqKeyReg = this.#emitTransactionalCounterAlloc(
            `__seq__:${rel.name}`,
            rel,
          ).reg;
        }
      }
      const rawKey = hasExplicitKey
        ? this.#emitExpr(args[0])
        : (boundKey ?? this.#emitPayloadKey(rel, args[0]));
      const key = this.#coerceToUtf8(rawKey);
      const payloadExpr = hasExplicitKey ? args[1] : args[0];
      const slotValues = this.#buildTupleSlotValues(
        rel,
        payloadExpr,
        key,
        seqKeyReg,
      );
      const explicitTargetConf = hasExplicitKey && args[2]
        ? readNumberValue(args[2])
        : undefined;
      const targetMaxConfId = explicitTargetConf ??
        rel.sharedPartitionMaxExistenceConfId;

      this.#instructions.push({
        op: "write_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        slotValues,
        targetMaxConfId,
      });
      return key;
    }

    if (
      method === "delete" ||
      method === "remove" ||
      method === "removeByValue"
    ) {
      this.#writeRelations.add(rel.relationId);
      const rawKey = args[0]
        ? this.#emitExpr(args[0])
        : (boundKey ?? this.#emitDefaultOfType("utf8"));
      const key = this.#coerceToUtf8(rawKey);
      const explicitTargetConf = args[1] ? readNumberValue(args[1]) : undefined;
      this.#instructions.push({
        op: "delete_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        targetMaxConfId: explicitTargetConf ??
          rel.sharedPartitionMaxExistenceConfId,
      });
      return this.#emitConstNull();
    }

    return this.#emitConstNull();
  }

  #emitPayloadKey(
    rel: RelationSchema,
    payloadArg: ts.Expression | undefined,
  ): SsaBinding {
    if (payloadArg) {
      const unwrapped = unwrapExpression(payloadArg);
      if (ts.isObjectLiteralExpression(unwrapped)) {
        const pkName = rel.columns.find((c) =>
          rel.primaryKeyFieldUids.includes(c.fieldUid)
        )?.name ?? "id";
        const pkExpr = findObjectProp(unwrapped, pkName);
        if (pkExpr) return this.#coerceToUtf8(this.#emitExpr(pkExpr));
      }
    }
    return this.#emitDefaultOfType("utf8");
  }
}

/**
 * Helper for `compilePatternSource()`, which inspects a filter predicate AST
 * to collect referenced column names on the row parameter.
 */
function collectFilterColumns(fn: FunctionLike): string[] {
  const cols: string[] = [];
  const rowParam = fn.parameters[0];
  const rowParamName = rowParam && ts.isIdentifier(rowParam.name)
    ? rowParam.name.text
    : undefined;
  if (!fn.body) return cols;

  const visit = (node: ts.Node): void => {
    if (
      ts.isPropertyAccessExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === rowParamName
    ) {
      cols.push(node.name.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(fn.body);
  return cols;
}

/**
 * Helper for `compilePatternSource()`, which lowers a JSX element or fragment
 * into template HTML, `data-cf-slot` bindings, `userInputSlots`, and
 * `firstScreenCompanionEdges`.
 */
class JsxSurfaceLowerer {
  #holeCounter = 0;
  #slotBindings: SlotBindingSpec[] = [];
  #userInputSlots: string[] = [];
  #companionEdges: CompanionEdgeSpec[] = [];
  #referencedOperators: {
    readonly operatorId: string;
    readonly line: number;
  }[] = [];
  #sourceFile: ts.SourceFile;
  #bindingOperators: ReadonlyMap<string, OperatorMeta>;
  #relationsByName: ReadonlyMap<string, RelationSchema>;

  /** Constructs an instance for lowering one UI surface subtree. */
  constructor(
    sourceFile: ts.SourceFile,
    bindingOperators: ReadonlyMap<string, OperatorMeta>,
    relationsByName: ReadonlyMap<string, RelationSchema>,
  ) {
    this.#sourceFile = sourceFile;
    this.#bindingOperators = bindingOperators;
    this.#relationsByName = relationsByName;
  }

  //
  // Instance members
  //

  /** Emits a `UiSurfaceManifest` and returns any referenced operator IDs. */
  lower(
    root: ts.JsxElement | ts.JsxSelfClosingElement | ts.JsxFragment,
    surfaceId: string,
    trusted: boolean,
    explicitSourceOpId: string,
  ): {
    readonly manifest: UiSurfaceManifest;
    readonly referencedOperators: readonly {
      readonly operatorId: string;
      readonly line: number;
    }[];
  } {
    const htmlTemplate = this.#renderNode(root);
    const sourceOperatorId = explicitSourceOpId ||
      (this.#referencedOperators[0]?.operatorId ?? "root");

    return {
      manifest: {
        surfaceId,
        trusted,
        sourceOperatorId,
        htmlTemplate,
        slotBindings: this.#slotBindings,
        userInputSlots: this.#userInputSlots,
        firstScreenCompanionEdges: this.#companionEdges,
      },
      referencedOperators: this.#referencedOperators,
    };
  }

  #nextHole(
    expr: ts.Expression,
    sinkClass: "display" | "remote_load" | "text_integrity",
  ): string {
    const holeName = `hole_${this.#holeCounter}`;
    this.#holeCounter += 1;
    const slotId = this.#resolveExpressionSlotId(expr);
    this.#slotBindings.push({ holeName, slotId, sinkClass });
    this.#recordOperatorRef(expr);
    return holeName;
  }

  #resolveExpressionSlotId(expr: ts.Expression): SlotId {
    const unwrapped = unwrapExpression(expr);
    if (ts.isPropertyAccessExpression(unwrapped)) {
      const propName = unwrapped.name.text;
      if (ts.isIdentifier(unwrapped.expression)) {
        const boundOp = this.#bindingOperators.get(unwrapped.expression.text);
        const opCol = boundOp?.relationSchema?.columns.find((c) =>
          c.name === propName
        );
        if (opCol) return opCol.slotId;
      }
      for (const rel of this.#relationsByName.values()) {
        const col = rel.columns.find((c) => c.name === propName);
        if (col) return col.slotId;
      }
      let hash = 0;
      for (let i = 0; i < propName.length; i++) {
        hash = (hash * 31 + propName.charCodeAt(i)) & 0x7fff;
      }
      return hash % 64;
    }
    return 0;
  }

  #recordOperatorRef(expr: ts.Expression): void {
    const visit = (node: ts.Node): void => {
      if (ts.isIdentifier(node)) {
        const op = this.#bindingOperators.get(node.text);
        if (op) {
          const line = this.#sourceFile.getLineAndCharacterOfPosition(
            node.getStart(this.#sourceFile),
          ).line + 1;
          this.#referencedOperators.push({
            operatorId: op.operatorId,
            line,
          });
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(expr);
  }

  #renderNode(node: ts.JsxChild): string {
    if (ts.isJsxText(node)) {
      return node.getText(this.#sourceFile);
    }
    if (ts.isJsxExpression(node)) {
      if (!node.expression) return "";
      const unwrapped = unwrapExpression(node.expression);
      this.#recordOperatorRef(unwrapped);

      if (
        ts.isCallExpression(unwrapped) &&
        ts.isPropertyAccessExpression(unwrapped.expression) &&
        unwrapped.expression.name.text === "map"
      ) {
        this.#recordOperatorRef(unwrapped.expression.expression);
        const cb = unwrapped.arguments[0];
        if (
          cb &&
          (ts.isArrowFunction(cb) || ts.isFunctionExpression(cb)) &&
          cb.body
        ) {
          const jsxBody = this.#findFirstJsx(cb.body);
          if (jsxBody) {
            return `<!--@for-->${this.#renderNode(jsxBody)}<!--/@for-->`;
          }
        }
      }

      const isTextInteg = ts.isCallExpression(unwrapped) &&
        ts.isIdentifier(unwrapped.expression) &&
        unwrapped.expression.text === "TextIntegrity";
      const hole = this.#nextHole(
        unwrapped,
        isTextInteg ? "text_integrity" : "display",
      );
      return `<span data-cf-slot="${hole}"></span>`;
    }
    if (ts.isJsxFragment(node)) {
      return node.children.map((c) => this.#renderNode(c)).join("");
    }
    if (ts.isJsxSelfClosingElement(node)) {
      return this.#renderElement(
        node.tagName.getText(this.#sourceFile),
        node.attributes,
        [],
      );
    }
    if (ts.isJsxElement(node)) {
      return this.#renderElement(
        node.openingElement.tagName.getText(this.#sourceFile),
        node.openingElement.attributes,
        Array.from(node.children),
      );
    }
    return "";
  }

  #findFirstJsx(
    node: ts.Node,
  ): ts.JsxElement | ts.JsxSelfClosingElement | ts.JsxFragment | undefined {
    const unwrapped = ts.isExpression(node) ? unwrapExpression(node) : node;
    if (
      ts.isJsxElement(unwrapped) ||
      ts.isJsxSelfClosingElement(unwrapped) ||
      ts.isJsxFragment(unwrapped)
    ) {
      return unwrapped;
    }
    let found:
      | ts.JsxElement
      | ts.JsxSelfClosingElement
      | ts.JsxFragment
      | undefined;
    ts.forEachChild(unwrapped, (child) => {
      if (!found) found = this.#findFirstJsx(child);
    });
    return found;
  }

  #renderElement(
    tagName: string,
    attributes: ts.JsxAttributes,
    children: readonly ts.JsxChild[],
  ): string {
    if (tagName === "Companion" || tagName === "FirstScreenCompanion") {
      let edgeName = "companion";
      let targetSpaceDid: string | undefined;
      let subPlanOperatorId = "root";
      for (const attr of attributes.properties) {
        if (!ts.isJsxAttribute(attr) || !attr.initializer) continue;
        const name = attr.name.getText(this.#sourceFile);
        if (ts.isStringLiteral(attr.initializer)) {
          if (name === "edge" || name === "name") {
            edgeName = attr.initializer.text;
          } else if (name === "space" || name === "targetSpaceDid") {
            targetSpaceDid = attr.initializer.text;
          }
        } else if (
          ts.isJsxExpression(attr.initializer) &&
          attr.initializer.expression &&
          name === "source"
        ) {
          const id = unwrapExpression(attr.initializer.expression);
          if (ts.isIdentifier(id)) {
            subPlanOperatorId = this.#bindingOperators.get(id.text)
              ?.operatorId ?? id.text;
          }
        }
      }
      this.#companionEdges.push({
        edgeName,
        ...(targetSpaceDid !== undefined ? { targetSpaceDid } : {}),
        subPlanOperatorId,
      });
      return `<div data-cf-companion="${edgeName}"></div>`;
    }

    const attrsOut: string[] = [];
    for (const attr of attributes.properties) {
      if (!ts.isJsxAttribute(attr)) continue;
      const name = attr.name.getText(this.#sourceFile);
      if (
        tagName === "TrustedSurface" &&
        (name === "source" || name === "data" || name === "id" ||
          name === "surfaceId")
      ) {
        continue;
      }
      if (!attr.initializer) {
        attrsOut.push(name);
        continue;
      }
      if (ts.isStringLiteral(attr.initializer)) {
        attrsOut.push(`${name}="${attr.initializer.text}"`);
        continue;
      }
      if (ts.isJsxExpression(attr.initializer) && attr.initializer.expression) {
        const expr = attr.initializer.expression;
        if (
          name.startsWith("$") ||
          name === "userInput" ||
          tagName === "UserInput"
        ) {
          const slotName = ts.isIdentifier(expr)
            ? expr.text
            : name.replace(/^\$/, "");
          if (!this.#userInputSlots.includes(slotName)) {
            this.#userInputSlots.push(slotName);
          }
          attrsOut.push(`data-cf-input="${slotName}"`);
          continue;
        }
        if (/^on([A-Z]|cf-|-)/.test(name)) {
          attrsOut.push(`${name}="handler"`);
          continue;
        }
        const sinkClass: "display" | "remote_load" | "text_integrity" =
          REMOTE_LOAD_ATTRS.has(name)
            ? "remote_load"
            : name === "textIntegrity" || name === "integrity"
            ? "text_integrity"
            : "display";
        const hole = this.#nextHole(expr, sinkClass);
        attrsOut.push(`data-cf-slot="${hole}"`);
      }
    }

    const attrSuffix = attrsOut.length > 0 ? ` ${attrsOut.join(" ")}` : "";
    const renderedChildren = children.map((c) => this.#renderNode(c)).join("");
    const safeTag = tagName === "TrustedSurface"
      ? "div"
      : CF_KNOWN_UI_TAGS.has(tagName)
      ? tagName
      : tagName;
    return `<${safeTag}${attrSuffix}>${renderedChildren}</${safeTag}>`;
  }
}

/**
 * Compiles a TypeScript/JSX pattern module into a content-addressed
 * `PlanBundle` with relational operators, verified `TypedSSA` functions, UI
 * surface manifests, rules, legacy compartment fallbacks, and diagnostics.
 */
export function compilePatternSource(
  options: CompilePatternOptions,
): PlanBundle {
  const scriptKind = options.file.endsWith(".tsx")
    ? ts.ScriptKind.TSX
    : ts.ScriptKind.TS;
  const sourceFile = ts.createSourceFile(
    options.file,
    options.sourceText,
    ts.ScriptTarget.Latest,
    true,
    scriptKind,
  );

  const patternName = options.patternName ??
    basename(options.file).replace(/\.(tsx?|jsx?)$/, "");
  const pieceCodeEpoch = options.pieceCodeEpoch ?? 1;
  const executionProfileCid = options.executionProfileCid ??
    DEFAULT_EXECUTION_PROFILE_CID;
  const defaultSponsorDid = options.defaultSponsorDid ?? DEFAULT_SPONSOR_DID;

  const localFunctions = collectLocalFunctions(sourceFile);
  const { specs: typeSpecs, aliases: typeAliases } = collectTypeSpecs(
    sourceFile,
  );
  const constStrings = collectConstStrings(sourceFile);
  const constScalars = collectConstScalars(sourceFile);

  const relations: RelationSchema[] = [];
  const relationsByName = new Map<string, RelationSchema>();
  const relationsById = new Map<RelationId, RelationSchema>();
  const capColumnSsaTypes = new Map<string, SsaValueType>();
  const operators: GraphOperator[] = [];
  const operatorsById = new Map<string, OperatorMeta>();
  const bindingOperators = new Map<string, OperatorMeta>();
  const wishCompanionEdges: CompanionEdgeSpec[] = [];
  const functions: TypedSsaFunction[] = [];
  const functionNames = new Map<string, string>();
  const handlers: HandlerManifest[] = [];
  const views: ViewManifest[] = [];
  const surfaces: UiSurfaceManifest[] = [];
  const rules: RuleManifest[] = [];
  const legacyNodes: LegacyCompartmentNode[] = [];
  const diagnostics: CompileDiagnostic[] = [];
  const loweredBuilderCalls = new Set<ts.CallExpression>();

  let nextRelationId = 1;
  let nextFieldUid = 1;
  let nextOpId = 1;
  let nextFnId = 1;
  let nextLegacyId = 1;
  let nextSurfaceId = 1;
  let nextRuleId = 1;
  let nextHandlerId = 1;
  let nextViewId = 1;
  let insideDefineViewDepth = 0;

  const allocRelationId = (explicitId?: number): RelationId => {
    if (explicitId !== undefined) {
      if (explicitId >= nextRelationId) {
        nextRelationId = explicitId + 1;
      }
      return explicitId;
    }
    while (relationsById.has(nextRelationId)) {
      nextRelationId += 1;
    }
    return nextRelationId++;
  };

  const allocFieldUid = (explicitUid?: number): FieldUid => {
    if (explicitUid !== undefined) {
      if (explicitUid >= nextFieldUid) {
        nextFieldUid = explicitUid + 1;
      }
      return explicitUid;
    }
    return nextFieldUid++;
  };

  const lineOf = (node: ts.Node): number =>
    sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile)).line +
    1;

  const addDiagnostic = (diag: CompileDiagnostic): void => {
    diagnostics.push(diag);
  };

  const registerRelation = (
    symbolName: string | undefined,
    tableKind: "relation" | "statement",
    typeArgs: ts.NodeArray<ts.TypeNode> | undefined,
    args: ts.NodeArray<ts.Expression> | undefined,
  ): RelationSchema => {
    const firstArg = args?.[0];
    const secondArg = args?.[1];
    const explicitName = readStringOrConst(firstArg, constStrings);
    const configObj = asObjectLiteral(secondArg) ?? asObjectLiteral(firstArg);

    const explicitRelationId = configObj
      ? readNumberValue(findObjectProp(configObj, "relationId"))
      : undefined;
    const relationId = allocRelationId(explicitRelationId);
    const descriptorId =
      (configObj
        ? readNumberValue(findObjectProp(configObj, "descriptorId"))
        : undefined) ?? 1;

    const name = explicitName ??
      (configObj
        ? readStringOrConst(findObjectProp(configObj, "name"), constStrings)
        : undefined) ??
      symbolName ??
      `rel_${relationId}`;

    const skipPolicyRaw = configObj
      ? readStringOrConst(findObjectProp(configObj, "skipPolicy"), constStrings)
      : undefined;
    const skipPolicy: SkipPolicy = skipPolicyRaw === "audited"
      ? "audited"
      : "forbidden";

    const explicitMaxExistenceConf = configObj
      ? readNumberValue(
        findObjectProp(configObj, "sharedPartitionMaxExistenceConfId"),
      )
      : undefined;
    const confidentialityTier = configObj
      ? readStringOrConst(
        findObjectProp(configObj, "confidentiality"),
        constStrings,
      )
      : undefined;
    const maxExistenceConf: ConfClassId = explicitMaxExistenceConf ??
      (confidentialityTier === "owner-private"
        ? 2
        : confidentialityTier === "team-eng"
        ? 1
        : 0);

    const announcedAcrossSpaces =
      (configObj
        ? readBooleanValue(findObjectProp(configObj, "announcedAcrossSpaces"))
        : undefined) ?? false;

    const writeAuthorizedPrincipals = configObj
      ? readStringArray(
        findObjectProp(configObj, "writeAuthorizedPrincipals"),
        constStrings,
      )
      : [];

    const columns: ColumnDescriptor[] = [];
    const seenColNames = new Set<string>();

    if (configObj) {
      const colsExpr = findObjectProp(configObj, "columns") ??
        findObjectProp(configObj, "fields") ??
        findObjectProp(configObj, "schema");
      const colsObj = asObjectLiteral(colsExpr);
      if (colsObj) {
        for (const prop of colsObj.properties) {
          if (!ts.isPropertyAssignment(prop)) continue;
          const colName = ts.isIdentifier(prop.name)
            ? prop.name.text
            : ts.isStringLiteral(prop.name)
            ? prop.name.text
            : undefined;
          if (!colName) continue;
          seenColNames.add(colName);
          const init = unwrapExpression(prop.initializer);
          let kind: ColumnKind = "utf8";
          let nullable = false;
          let explicitFieldUid: number | undefined;
          let declaredConfId: ConfClassId | undefined;
          let requiredIntegFloor: readonly string[] | undefined;
          let defaultValue: ScalarValue | undefined;

          const directKind = readStringOrConst(init, constStrings);
          let capSsaOverride: SsaValueType | undefined;
          if (directKind !== undefined) {
            kind = parseColumnKind(directKind);
            if (directKind.startsWith("cap_")) {
              capSsaOverride = parseSsaValueType(directKind);
            }
          } else if (ts.isObjectLiteralExpression(init)) {
            const rawKind = readStringOrConst(
              findObjectProp(init, "kind"),
              constStrings,
            );
            kind = parseColumnKind(rawKind);
            if (rawKind?.startsWith("cap_")) {
              capSsaOverride = parseSsaValueType(rawKind);
            } else {
              const rawRight = readStringOrConst(
                findObjectProp(init, "right"),
                constStrings,
              );
              if (kind === "cap" && rawRight !== undefined) {
                capSsaOverride = capRightToSsaType(parseCapRight(rawRight));
              }
            }
            nullable = readBooleanValue(findObjectProp(init, "nullable")) ??
              false;
            explicitFieldUid = readNumberValue(
              findObjectProp(init, "fieldUid"),
            );
            declaredConfId = readNumberValue(
              findObjectProp(init, "declaredConfId"),
            );
            const floor = readStringArray(
              findObjectProp(init, "requiredIntegFloor"),
              constStrings,
            );
            if (floor.length > 0) requiredIntegFloor = floor;
            const defExpr = findObjectProp(init, "defaultValue");
            if (defExpr !== undefined) {
              const lit = readScalarLiteral(defExpr, constScalars);
              if (lit !== undefined) defaultValue = lit;
            }
          }

          const slotId = columns.length;
          if (capSsaOverride !== undefined) {
            capColumnSsaTypes.set(`${relationId}:${slotId}`, capSsaOverride);
          }

          columns.push({
            slotId,
            fieldUid: allocFieldUid(explicitFieldUid),
            name: colName,
            kind,
            nullable,
            ...(declaredConfId !== undefined ? { declaredConfId } : {}),
            ...(requiredIntegFloor !== undefined ? { requiredIntegFloor } : {}),
            ...(defaultValue !== undefined ? { defaultValue } : {}),
          });
        }
      }
    }

    if (typeArgs && typeArgs.length > 0) {
      const fields = resolveTypeFields(typeArgs[0], typeSpecs, typeAliases);
      for (const f of fields) {
        if (seenColNames.has(f.name)) continue;
        seenColNames.add(f.name);
        columns.push({
          slotId: columns.length,
          fieldUid: allocFieldUid(),
          name: f.name,
          kind: f.kind,
          nullable: f.nullable,
        });
      }
    }

    const pkNames = configObj
      ? readStringArray(
        findObjectProp(configObj, "primaryKey") ??
          findObjectProp(configObj, "primaryKeys") ??
          findObjectProp(configObj, "pk"),
        constStrings,
      )
      : [];
    const primaryKeyFieldUids: FieldUid[] = [];
    for (const pk of pkNames) {
      const col = columns.find((c) => c.name === pk);
      if (col) primaryKeyFieldUids.push(col.fieldUid);
    }
    if (primaryKeyFieldUids.length === 0 && columns.length > 0) {
      const idCol = columns.find((c) => c.name === "id") ?? columns[0];
      primaryKeyFieldUids.push(idCol.fieldUid);
    }

    const resolveOptionalColumnSlot = (
      slotPropName: string,
      colPropName: string,
    ): SlotId | undefined => {
      if (!configObj) return undefined;
      const slotExpr = findObjectProp(configObj, slotPropName);
      const slotNum = readNumberValue(slotExpr);
      if (slotNum !== undefined) return slotNum;
      const colName = readStringOrConst(
        slotExpr ?? findObjectProp(configObj, colPropName),
        constStrings,
      );
      if (colName !== undefined) {
        return columns.find((c) => c.name === colName)?.slotId;
      }
      return undefined;
    };

    const ownerPrincipalSlot = resolveOptionalColumnSlot(
      "ownerPrincipalSlot",
      "ownerColumn",
    );
    const recipientPrincipalSlot = resolveOptionalColumnSlot(
      "recipientPrincipalSlot",
      "recipientColumn",
    );
    const stampAuthoredByCaller = configObj
      ? readBooleanValue(findObjectProp(configObj, "stampAuthoredByCaller"))
      : undefined;
    const stampRepresentsCaller = configObj
      ? readBooleanValue(findObjectProp(configObj, "stampRepresentsCaller"))
      : undefined;

    let statementKeyLayout: RelationSchema["statementKeyLayout"];
    if (configObj) {
      const keyColsObj = asObjectLiteral(
        findObjectProp(configObj, "statementKeyColumns"),
      );
      const directLayoutObj = asObjectLiteral(
        findObjectProp(configObj, "statementKeyLayout"),
      );
      if (keyColsObj) {
        const colSlot = (prop: string): SlotId => {
          const colName = readStringOrConst(
            findObjectProp(keyColsObj, prop),
            constStrings,
          );
          return columns.find((c) => c.name === colName)?.slotId ?? 0;
        };
        statementKeyLayout = {
          subjectSlot: colSlot("subject"),
          targetSlot: colSlot("target"),
          issuerSlot: colSlot("issuer"),
          idSlot: colSlot("id"),
          payloadSlot: colSlot("payload"),
        };
      } else if (directLayoutObj) {
        statementKeyLayout = {
          subjectSlot:
            readNumberValue(findObjectProp(directLayoutObj, "subjectSlot")) ??
              0,
          targetSlot:
            readNumberValue(findObjectProp(directLayoutObj, "targetSlot")) ?? 0,
          issuerSlot:
            readNumberValue(findObjectProp(directLayoutObj, "issuerSlot")) ?? 0,
          idSlot: readNumberValue(findObjectProp(directLayoutObj, "idSlot")) ??
            0,
          payloadSlot:
            readNumberValue(findObjectProp(directLayoutObj, "payloadSlot")) ??
              0,
        };
      }
    }

    const schema: RelationSchema = {
      relationId,
      descriptorId,
      name,
      tableKind,
      primaryKeyFieldUids,
      columns,
      skipPolicy,
      sharedPartitionMaxExistenceConfId: maxExistenceConf,
      announcedAcrossSpaces,
      writeAuthorizedPrincipals,
      ...(ownerPrincipalSlot !== undefined ? { ownerPrincipalSlot } : {}),
      ...(recipientPrincipalSlot !== undefined
        ? { recipientPrincipalSlot }
        : {}),
      ...(stampAuthoredByCaller !== undefined ? { stampAuthoredByCaller } : {}),
      ...(stampRepresentsCaller !== undefined ? { stampRepresentsCaller } : {}),
      ...(statementKeyLayout !== undefined ? { statementKeyLayout } : {}),
    };

    relations.push(schema);
    relationsById.set(schema.relationId, schema);
    relationsByName.set(name, schema);
    if (symbolName) relationsByName.set(symbolName, schema);
    return schema;
  };

  // First pass: collect all declared Relation / AspectDef / Statement schemas.
  const collectRelations = (node: ts.Node): void => {
    if (ts.isVariableDeclaration(node) && node.initializer) {
      const init = unwrapExpression(node.initializer);
      const symbolName = ts.isIdentifier(node.name)
        ? node.name.text
        : undefined;
      if (ts.isCallExpression(init) && ts.isIdentifier(init.expression)) {
        const callee = init.expression.text;
        if (RELATION_CTOR_NAMES.has(callee)) {
          registerRelation(
            symbolName,
            "relation",
            init.typeArguments ??
              (node.type && ts.isTypeReferenceNode(node.type)
                ? node.type.typeArguments
                : undefined),
            init.arguments,
          );
          return;
        }
        if (ASPECT_CTOR_NAMES.has(callee)) {
          registerRelation(
            symbolName,
            "statement",
            init.typeArguments ??
              (node.type && ts.isTypeReferenceNode(node.type)
                ? node.type.typeArguments
                : undefined),
            init.arguments,
          );
          return;
        }
      }
      if (node.type && ts.isTypeReferenceNode(node.type)) {
        const typeName = node.type.typeName.getText(sourceFile);
        if (typeName === "Relation") {
          const objArgs = ts.isObjectLiteralExpression(init)
            ? ts.factory.createNodeArray([init])
            : undefined;
          registerRelation(
            symbolName,
            "relation",
            node.type.typeArguments,
            objArgs,
          );
          return;
        }
        if (typeName === "Statement" || typeName === "AspectDef") {
          const objArgs = ts.isObjectLiteralExpression(init)
            ? ts.factory.createNodeArray([init])
            : undefined;
          registerRelation(
            symbolName,
            "statement",
            node.type.typeArguments,
            objArgs,
          );
          return;
        }
      }
    }
    ts.forEachChild(node, collectRelations);
  };
  collectRelations(sourceFile);

  const registerCfFieldRelation = (
    field: TypeFieldSpec,
    requireExplicitWrapper: boolean,
  ): void => {
    if (relationsByName.has(field.name)) return;
    const unwrapped = unwrapCfType(field.typeNode, typeAliases);
    if (unwrapped.isStream || unwrapped.isSessionScoped) return;
    if (
      requireExplicitWrapper &&
      !unwrapped.ownerProtected &&
      !unwrapped.isStatement
    ) {
      return;
    }

    const isStatement = unwrapped.isStatement ||
      CF_STATEMENT_FIELD_NAMES.has(field.name);
    const tableKind: "relation" | "statement" = isStatement
      ? "statement"
      : "relation";
    const skipPolicy: SkipPolicy = isStatement
      ? unwrapped.skipPolicy
      : "forbidden";
    const writeAuthorizedPrincipals = unwrapped.ownerProtected
      ? ["owner"]
      : ["*"];

    const columns: ColumnDescriptor[] = [];
    const seen = new Set<string>();
    const addCol = (
      name: string,
      kind: ColumnKind,
      nullable: boolean,
    ): void => {
      if (seen.has(name)) return;
      seen.add(name);
      columns.push({
        slotId: columns.length,
        fieldUid: nextFieldUid++,
        name,
        kind,
        nullable,
      });
    };

    const inner = unwrapped.innerNode;
    if (inner && ts.isArrayTypeNode(inner)) {
      const elemFields = resolveTypeFields(
        inner.elementType,
        typeSpecs,
        typeAliases,
      );
      if (elemFields.length > 0) {
        for (const ef of elemFields) addCol(ef.name, ef.kind, ef.nullable);
      } else {
        addCol("id", "utf8", false);
        addCol("value", typeNodeToColumn(inner.elementType).kind, true);
      }
    } else if (
      inner &&
      ts.isTypeReferenceNode(inner) &&
      inner.typeName.getText(sourceFile) === "Array" &&
      inner.typeArguments?.[0]
    ) {
      const elemFields = resolveTypeFields(
        inner.typeArguments[0],
        typeSpecs,
        typeAliases,
      );
      if (elemFields.length > 0) {
        for (const ef of elemFields) addCol(ef.name, ef.kind, ef.nullable);
      } else {
        addCol("id", "utf8", false);
        addCol(
          "value",
          typeNodeToColumn(inner.typeArguments[0]).kind,
          true,
        );
      }
    } else if (
      inner &&
      ts.isTypeReferenceNode(inner) &&
      inner.typeName.getText(sourceFile) === "Record" &&
      inner.typeArguments &&
      inner.typeArguments.length >= 2
    ) {
      addCol("key", "utf8", false);
      const valFields = resolveTypeFields(
        inner.typeArguments[1],
        typeSpecs,
        typeAliases,
      );
      if (valFields.length > 0) {
        for (const vf of valFields) addCol(vf.name, vf.kind, vf.nullable);
      } else {
        addCol(
          "value",
          typeNodeToColumn(inner.typeArguments[1]).kind,
          true,
        );
      }
    } else if (inner) {
      const objFields = resolveTypeFields(inner, typeSpecs, typeAliases);
      if (objFields.length > 0) {
        for (const ofield of objFields) {
          addCol(ofield.name, ofield.kind, ofield.nullable);
        }
      } else {
        addCol("id", "utf8", false);
        addCol(field.name, field.kind, field.nullable);
      }
    } else {
      addCol("id", "utf8", false);
      addCol(field.name, field.kind, field.nullable);
    }

    const pkCol = columns.find((c) => c.name === "id") ??
      columns.find((c) => c.name === "key") ??
      columns.find((c) => c.name === "shortName") ??
      columns.find((c) => c.kind === "utf8") ??
      columns[0];
    const primaryKeyFieldUids = pkCol ? [pkCol.fieldUid] : [];

    const schema: RelationSchema = {
      relationId: allocRelationId(),
      descriptorId: 1,
      name: field.name,
      tableKind,
      primaryKeyFieldUids,
      columns,
      skipPolicy,
      sharedPartitionMaxExistenceConfId: 0,
      announcedAcrossSpaces: isStatement,
      writeAuthorizedPrincipals,
    };
    relations.push(schema);
    relationsById.set(schema.relationId, schema);
    relationsByName.set(field.name, schema);
  };

  // Second sub-pass: extract RelationSchemas from real CF `pattern<Input, Output>` signatures.
  const collectPatternInputSchemas = (node: ts.Node): void => {
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "pattern" &&
      node.typeArguments &&
      node.typeArguments.length >= 1
    ) {
      const inputFields = resolveTypeFields(
        node.typeArguments[0],
        typeSpecs,
        typeAliases,
      );
      for (const field of inputFields) {
        registerCfFieldRelation(field, false);
      }
      if (node.typeArguments.length >= 2) {
        const outputFields = resolveTypeFields(
          node.typeArguments[1],
          typeSpecs,
          typeAliases,
        );
        for (const field of outputFields) {
          registerCfFieldRelation(field, true);
        }
      }
    }
    ts.forEachChild(node, collectPatternInputSchemas);
  };
  collectPatternInputSchemas(sourceFile);

  const registerWishCapability = (
    varName: string | undefined,
    query: string,
  ): OperatorMeta => {
    const capName = `wish:${query}`;
    let schema = relationsByName.get(capName);
    if (!schema) {
      const idCol: ColumnDescriptor = {
        slotId: 0,
        fieldUid: nextFieldUid++,
        name: "id",
        kind: "utf8",
        nullable: false,
      };
      const capCol: ColumnDescriptor = {
        slotId: 1,
        fieldUid: nextFieldUid++,
        name: "cap",
        kind: "cap",
        nullable: true,
      };
      schema = {
        relationId: allocRelationId(),
        descriptorId: 1,
        name: capName,
        tableKind: "relation",
        primaryKeyFieldUids: [idCol.fieldUid],
        columns: [idCol, capCol],
        skipPolicy: "forbidden",
        sharedPartitionMaxExistenceConfId: 0,
        announcedAcrossSpaces: false,
        writeAuthorizedPrincipals: ["*"],
      };
      relations.push(schema);
      relationsById.set(schema.relationId, schema);
      relationsByName.set(capName, schema);
    }
    const operatorId = `op_${nextOpId++}`;
    operators.push({
      kind: "scan",
      operatorId,
      relationId: schema.relationId,
    });
    const meta: OperatorMeta = {
      operatorId,
      baseRelationId: schema.relationId,
      relationSchema: schema,
      attachedAspectIds: [],
      isBounded: true,
    };
    operatorsById.set(operatorId, meta);
    if (varName) bindingOperators.set(varName, meta);
    if (!wishCompanionEdges.some((e) => e.edgeName === query)) {
      wishCompanionEdges.push({
        edgeName: query,
        subPlanOperatorId: operatorId,
      });
    }
    return meta;
  };

  const emitLegacy = (
    fn: FunctionLike,
    reason: string,
    callNode: ts.Node,
    kind?: CallbackKind,
  ): LegacyCompartmentNode => {
    const line = lineOf(callNode);
    const referenced = new Set<RelationId>();
    const written = new Set<RelationId>();
    const scanRefs = (n: ts.Node): void => {
      if (ts.isIdentifier(n)) {
        const rel = relationsByName.get(n.text);
        if (rel) referenced.add(rel.relationId);
      } else if (
        ts.isCallExpression(n) &&
        ts.isPropertyAccessExpression(n.expression) &&
        ts.isIdentifier(n.expression.expression)
      ) {
        const rel = relationsByName.get(n.expression.expression.text);
        const method = n.expression.name.text;
        if (
          rel &&
          (method === "set" || method === "insert" || method === "put" ||
            method === "upsert" || method === "update" || method === "push" ||
            method === "delete" || method === "remove")
        ) {
          written.add(rel.relationId);
        }
      }
      ts.forEachChild(n, scanRefs);
    };
    if (fn.body) scanRefs(fn.body);

    const inputRelations = referenced.size > 0
      ? Array.from(referenced).sort((a, b) => a - b)
      : relations.map((r) => r.relationId);
    const outputRelations =
      (kind === "handler" || kind === "action") && written.size > 0
        ? Array.from(written).sort((a, b) => a - b)
        : [];

    const node: LegacyCompartmentNode = {
      nodeId: `legacy_${nextLegacyId++}`,
      sourceLocation: `${options.file}:${line}`,
      reason,
      inputRelations,
      outputRelations,
    };
    legacyNodes.push(node);
    addDiagnostic({
      code: "LEGACY_COMPARTMENT",
      severity: "cost-opt-in",
      file: options.file,
      line,
      message: `Callback at ${options.file}:${line} falls back to SES ` +
        `LegacyCompartmentNode (${reason}).`,
    });
    return node;
  };

  const lowerCallback = (
    fn: FunctionLike,
    name: string,
    kind: CallbackKind,
    callNode: ts.Node,
    lowerOpts: LowerFunctionOptions = {},
  ): {
    readonly ssaFn: TypedSsaFunction;
    readonly outputSchema?: RelationSchema;
  } | undefined => {
    const verdict = classifyCallback(fn, kind);
    if (verdict.classification === "reactive-write-refactor") {
      addDiagnostic({
        code: "REACTIVE_WRITE_FORBIDDEN",
        severity: "error",
        file: options.file,
        line: lineOf(callNode),
        message: `Reactive callback \`${name}\` mutates state (${
          verdict.reason ?? "reactive-write"
        }); move writes to a handler.`,
      });
      return undefined;
    }
    if (verdict.classification === "legacy-compartment") {
      const canLowerDateNow = (kind === "handler" || kind === "action") &&
        verdict.reason === "date-now";
      if (!canLowerDateNow) {
        emitLegacy(fn, verdict.reason ?? "legacy-js", callNode, kind);
        return undefined;
      }
    }
    const role = kind === "handler" || kind === "action" ? "handler" : "kernel";
    const emitter = new SsaEmitter(
      relationsByName,
      constScalars,
      constStrings,
      localFunctions,
      capColumnSsaTypes,
    );
    const ssaFn = emitter.lowerFunction(fn, name, role, lowerOpts);
    if (emitter.usedDateNow) {
      addDiagnostic({
        code: "NON_INCREMENTAL_FALLBACK",
        severity: "info",
        file: options.file,
        line: lineOf(callNode),
        message: `\`Date.now()\` in \`${name}\` lowered deterministically to ` +
          "`event.timeSec * 1000`.",
      });
    }
    functions.push(ssaFn);
    return { ssaFn, outputSchema: emitter.outputRelationSchema };
  };

  const resolveSlotId = (
    schema: RelationSchema | undefined,
    colName: string | undefined,
    fallback = 0,
  ): SlotId => {
    if (!schema || !colName) return fallback;
    const col = schema.columns.find((c) => c.name === colName);
    return col ? col.slotId : fallback;
  };

  const resolveRelationArg = (
    expr: ts.Expression | undefined,
  ): RelationSchema | undefined => {
    if (!expr) return undefined;
    const unwrapped = unwrapExpression(expr);
    if (ts.isIdentifier(unwrapped)) {
      return relationsByName.get(unwrapped.text);
    }
    const name = readStringOrConst(unwrapped, constStrings);
    if (name) return relationsByName.get(name);
    return undefined;
  };

  const checkClearedPolicy = (
    meta: OperatorMeta,
    rowMode: RowMode,
    node: ts.Node,
  ): void => {
    if (rowMode !== "cleared") return;
    const checkedIds: RelationId[] = [];
    if (meta.relationSchema?.tableKind === "statement") {
      checkedIds.push(meta.relationSchema.relationId);
    }
    for (const id of meta.attachedAspectIds) checkedIds.push(id);

    for (const relId of checkedIds) {
      const schema = relationsById.get(relId);
      if (schema && schema.skipPolicy === "forbidden") {
        addDiagnostic({
          code: "UNSAFE_SKIP_POLICY",
          severity: "error",
          file: options.file,
          line: lineOf(node),
          message: `Query requests \`rowMode: "cleared"\` on ` +
            `\`${schema.name}\` whose \`skipPolicy\` is \`"forbidden"\` ` +
            "(CFC §8.17).",
        });
      }
    }
  };

  /**
   * Lowers a relational query chain expression (`scan`, `.filter`, `.map`,
   * `.innerJoin`, `.withAspect`, `.withAspects`, `.aggregate`, `.topK`,
   * `.orderBy`, `.sort`, `.limit`, `.slice`, `.distinct`, or CF collection
   * helpers), returning its `OperatorMeta` when `expr` represents a query.
   */
  const ensureScan = (schema: RelationSchema): OperatorMeta => {
    const existing = Array.from(operatorsById.values()).find((m) =>
      m.relationSchema?.relationId === schema.relationId &&
      operators.some((op) =>
        op.operatorId === m.operatorId && op.kind === "scan"
      )
    );
    if (existing) return existing;
    const operatorId = `op_${nextOpId++}`;
    operators.push({
      kind: "scan",
      operatorId,
      relationId: schema.relationId,
    });
    const meta: OperatorMeta = {
      operatorId,
      baseRelationId: schema.relationId,
      relationSchema: schema,
      attachedAspectIds: [],
      isBounded: false,
    };
    operatorsById.set(operatorId, meta);
    return meta;
  };

  const inferSortSpec = (
    expr: ts.CallExpression,
    schema: RelationSchema | undefined,
  ): { readonly orderBySlot: SlotId; readonly direction: "asc" | "desc" } => {
    const firstArg = expr.arguments[0];
    if (firstArg) {
      const colName = readStringValue(firstArg);
      if (colName) {
        const dir = readStringValue(expr.arguments[1]) === "desc"
          ? "desc"
          : "asc";
        return {
          orderBySlot: resolveSlotId(schema, colName),
          direction: dir,
        };
      }
    }
    const cb = extractCallback(expr, localFunctions);
    if (cb && cb.body) {
      const paramA = cb.parameters[0]?.name.getText(sourceFile);
      const paramB = cb.parameters[1]?.name.getText(sourceFile);
      let matchedCol: string | undefined;
      let direction: "asc" | "desc" = "asc";

      const scanSortExpr = (n: ts.Node): void => {
        if (matchedCol) return;
        if (
          ts.isBinaryExpression(n) &&
          n.operatorToken.kind === ts.SyntaxKind.MinusToken
        ) {
          const left = unwrapExpression(n.left);
          const right = unwrapExpression(n.right);
          if (
            ts.isPropertyAccessExpression(left) &&
            ts.isPropertyAccessExpression(right) &&
            ts.isIdentifier(left.expression) &&
            ts.isIdentifier(right.expression) &&
            left.name.text === right.name.text
          ) {
            if (
              left.expression.text === paramB &&
              right.expression.text === paramA
            ) {
              matchedCol = left.name.text;
              direction = "desc";
              return;
            }
            if (
              left.expression.text === paramA &&
              right.expression.text === paramB
            ) {
              matchedCol = left.name.text;
              direction = "asc";
              return;
            }
          }
        }
        if (
          ts.isCallExpression(n) &&
          ts.isPropertyAccessExpression(n.expression) &&
          n.expression.name.text === "localeCompare" &&
          ts.isPropertyAccessExpression(n.expression.expression) &&
          ts.isIdentifier(n.expression.expression.expression)
        ) {
          const recvName = n.expression.expression.expression.text;
          matchedCol = n.expression.expression.name.text;
          direction = recvName === paramB ? "desc" : "asc";
          return;
        }
        ts.forEachChild(n, scanSortExpr);
      };
      scanSortExpr(cb.body);

      if (!matchedCol && paramA) {
        const findFirstProp = (n: ts.Node): void => {
          if (matchedCol) return;
          if (
            ts.isPropertyAccessExpression(n) &&
            ts.isIdentifier(n.expression) &&
            (n.expression.text === paramA || n.expression.text === paramB)
          ) {
            matchedCol = n.name.text;
            return;
          }
          ts.forEachChild(n, findFirstProp);
        };
        findFirstProp(cb.body);
      }

      if (matchedCol) {
        return {
          orderBySlot: resolveSlotId(schema, matchedCol),
          direction,
        };
      }
    }
    return { orderBySlot: 0, direction: "asc" };
  };

  const lowerQueryExpr = (
    rawExpr: ts.Expression,
    allowBareRelation = false,
  ): OperatorMeta | undefined => {
    const expr = unwrapExpression(rawExpr);

    if (
      ts.isBinaryExpression(expr) &&
      expr.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken
    ) {
      const leftMeta = lowerQueryExpr(expr.left, allowBareRelation);
      if (leftMeta) return leftMeta;
    }

    if (ts.isArrayLiteralExpression(expr) && expr.elements.length === 1) {
      const only = expr.elements[0];
      if (ts.isSpreadElement(only)) {
        return lowerQueryExpr(only.expression, allowBareRelation);
      }
    }

    if (ts.isIdentifier(expr)) {
      const bound = bindingOperators.get(expr.text);
      if (bound) return bound;
      if (allowBareRelation) {
        const rel = relationsByName.get(expr.text);
        if (rel) return ensureScan(rel);
      }
      return undefined;
    }

    if (
      ts.isPropertyAccessExpression(expr) &&
      allowBareRelation &&
      expr.name.text !== "length"
    ) {
      const propRel = relationsByName.get(expr.name.text);
      if (propRel) return ensureScan(propRel);
    }

    if (!ts.isCallExpression(expr)) return undefined;

    if (ts.isIdentifier(expr.expression)) {
      const fnName = expr.expression.text;
      if (fnName === "scan") {
        const schema = resolveRelationArg(expr.arguments[0]);
        if (!schema) return undefined;
        return ensureScan(schema);
      }
      if (fnName === "wish") {
        const arg0 = asObjectLiteral(expr.arguments[0]);
        const query = arg0
          ? readStringValue(findObjectProp(arg0, "query"))
          : readStringValue(expr.arguments[0]);
        if (query) {
          return registerWishCapability(undefined, query);
        }
        return undefined;
      }
      if (
        fnName === "reactionTalliesOf" ||
        fnName === "reactionTallies" ||
        fnName === "placeStats" ||
        fnName === "summarizePlaces" ||
        fnName === "viewPlaces"
      ) {
        const argMeta = expr.arguments[0]
          ? lowerQueryExpr(expr.arguments[0], true)
          : undefined;
        const fallbackRel = fnName.startsWith("reaction")
          ? relationsByName.get("reactions") ?? relations[0]
          : relationsByName.get("history") ??
            relationsByName.get("options") ??
            relations[0];
        const upstreamMeta = argMeta ??
          (fallbackRel ? ensureScan(fallbackRel) : undefined);
        if (!upstreamMeta) return undefined;
        const rowMode: RowMode =
          upstreamMeta.relationSchema?.skipPolicy === "audited"
            ? "cleared"
            : "fail";
        const operatorId = `op_${nextOpId++}`;
        operators.push({
          kind: "aggregate",
          operatorId,
          inputId: upstreamMeta.operatorId,
          groupBySlots: [0],
          aggKind: "count",
          rowMode,
        });
        const meta: OperatorMeta = {
          operatorId,
          relationSchema: upstreamMeta.relationSchema,
          attachedAspectIds: upstreamMeta.attachedAspectIds,
          isBounded: true,
        };
        operatorsById.set(operatorId, meta);
        return meta;
      }
      if (fnName === "crossrefTable") {
        const leftArg = expr.arguments[0]
          ? lowerQueryExpr(expr.arguments[0], true)
          : undefined;
        const leftSchema = relationsByName.get("topics") ?? relations[0];
        const leftMeta = leftArg ??
          (leftSchema ? ensureScan(leftSchema) : undefined);
        const stmtSchema = relationsByName.get("crossrefs") ??
          relationsByName.get("mentions") ??
          relations.find((r) => r.tableKind === "statement");
        if (!leftMeta || !stmtSchema) return leftMeta;
        const rowMode: RowMode = stmtSchema.skipPolicy === "audited"
          ? "cleared"
          : "fail";
        const operatorId = `op_${nextOpId++}`;
        operators.push({
          kind: "left_aspect_join",
          operatorId,
          leftInputId: leftMeta.operatorId,
          statementRelationId: stmtSchema.relationId,
          leftCapSlot: 0,
          cardinality: "many",
          acceptScope: "anySpaceMember",
          rowMode,
        });
        const meta: OperatorMeta = {
          operatorId,
          relationSchema: leftMeta.relationSchema,
          attachedAspectIds: [
            ...leftMeta.attachedAspectIds,
            stmtSchema.relationId,
          ],
          isBounded: leftMeta.isBounded,
        };
        operatorsById.set(operatorId, meta);
        return meta;
      }
      if (fnName === "cardRowsByActivity" || fnName === "mentionableIndex") {
        const argMeta = expr.arguments[0]
          ? lowerQueryExpr(expr.arguments[0], true)
          : undefined;
        const fallbackRel = relationsByName.get("topics") ??
          relationsByName.get("rooms") ??
          relations[0];
        const upstreamMeta = argMeta ??
          (fallbackRel ? ensureScan(fallbackRel) : undefined);
        if (!upstreamMeta) return undefined;
        if (fnName === "cardRowsByActivity") {
          const orderSlot = resolveSlotId(
            upstreamMeta.relationSchema,
            "lastActivityAt",
            resolveSlotId(upstreamMeta.relationSchema, "updatedAt", 0),
          );
          const operatorId = `op_${nextOpId++}`;
          operators.push({
            kind: "top_k",
            operatorId,
            inputId: upstreamMeta.operatorId,
            orderBySlot: orderSlot,
            direction: "desc",
            limit: 50,
          });
          const meta: OperatorMeta = {
            operatorId,
            relationSchema: upstreamMeta.relationSchema,
            attachedAspectIds: upstreamMeta.attachedAspectIds,
            isBounded: true,
          };
          operatorsById.set(operatorId, meta);
          return meta;
        }
        const projName = `proj_${nextFnId++}`;
        const operatorId = `op_${nextOpId++}`;
        operators.push({
          kind: "map_project",
          operatorId,
          inputId: upstreamMeta.operatorId,
          projectFn: projName,
        });
        const meta: OperatorMeta = {
          ...upstreamMeta,
          operatorId,
        };
        operatorsById.set(operatorId, meta);
        return meta;
      }
      return undefined;
    }

    if (!ts.isPropertyAccessExpression(expr.expression)) return undefined;
    const method = expr.expression.name.text;
    const recv = expr.expression.expression;

    if (method === "from" && ts.isIdentifier(recv) && recv.text === "Array") {
      if (expr.arguments[0]) {
        return lowerQueryExpr(expr.arguments[0], allowBareRelation);
      }
      return undefined;
    }

    if (method === "scan" && ts.isIdentifier(recv)) {
      const schema = relationsByName.get(recv.text);
      if (!schema) return undefined;
      return ensureScan(schema);
    }

    if (method === "get" && expr.arguments.length === 0) {
      const rel = resolveRelationArg(recv);
      if (rel) return ensureScan(rel);
      return lowerQueryExpr(recv, true);
    }

    const upstream = lowerQueryExpr(
      recv,
      allowBareRelation ||
        method === "filter" ||
        method === "map" ||
        method === "sort" ||
        method === "slice",
    );
    if (!upstream) return undefined;

    if (method === "filter") {
      const cb = extractCallback(expr, localFunctions);
      const fnName = `pred_${nextFnId++}`;
      if (cb) {
        lowerCallback(cb, fnName, "computed", expr, {
          defaultTupleSchema: upstream.relationSchema,
          coerceReturnToBool: true,
        });
        const optsExpr = asObjectLiteral(expr.arguments[1]);
        const hasIndexHint = optsExpr !== undefined &&
          (findObjectProp(optsExpr, "indexHint") !== undefined ||
            findObjectProp(optsExpr, "useIndex") !== undefined);

        if (
          insideDefineViewDepth === 0 &&
          !hasIndexHint &&
          upstream.relationSchema
        ) {
          const cols = collectFilterColumns(cb);
          if (cols.length > 0) {
            const pkUids = new Set(
              upstream.relationSchema.primaryKeyFieldUids,
            );
            const usesPk = cols.some((colName) => {
              const col = upstream.relationSchema?.columns.find((c) =>
                c.name === colName
              );
              return col !== undefined && pkUids.has(col.fieldUid);
            });
            if (!usesPk) {
              addDiagnostic({
                code: "UNINDEXED_SCAN",
                severity: "cost-opt-in",
                file: options.file,
                line: lineOf(expr),
                message: `Filter on non-primary-key column(s) ` +
                  `[${
                    cols.join(", ")
                  }] of \`${upstream.relationSchema.name}\` ` +
                  "without an index hint.",
              });
            }
          }
        }
      }
      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "filter",
        operatorId,
        inputId: upstream.operatorId,
        predicateFn: fnName,
      });
      const meta: OperatorMeta = {
        ...upstream,
        operatorId,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "map") {
      const cb = extractCallback(expr, localFunctions);
      const fnName = `proj_${nextFnId++}`;
      let projectedSchema: RelationSchema | undefined;
      if (cb) {
        const lowered = lowerCallback(cb, fnName, "computed", expr, {
          defaultTupleSchema: upstream.relationSchema,
        });
        projectedSchema = lowered?.outputSchema;
      }
      const operatorId = `op_${nextOpId++}`;
      const effectiveSchema = projectedSchema ?? upstream.relationSchema;
      const preservedSlots = projectedSchema
        ? undefined
        : upstream.relationSchema?.columns.map((c) => c.slotId);
      operators.push({
        kind: "map_project",
        operatorId,
        inputId: upstream.operatorId,
        projectFn: fnName,
        ...(preservedSlots ? { preservedSlots } : {}),
      });
      const meta: OperatorMeta = {
        ...upstream,
        operatorId,
        relationSchema: effectiveSchema,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "innerJoin" || method === "join") {
      const rightArg = expr.arguments[0];
      let rightMeta = rightArg ? lowerQueryExpr(rightArg, true) : undefined;
      if (!rightMeta) {
        const rightRel = resolveRelationArg(rightArg);
        if (rightRel) {
          rightMeta = ensureScan(rightRel);
        }
      }
      if (!rightMeta) return upstream;

      const optsExpr = asObjectLiteral(expr.arguments[1]);
      const leftKeyName = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "leftKey") ??
            findObjectProp(optsExpr, "leftColumn"),
          constStrings,
        )
        : readStringOrConst(expr.arguments[1], constStrings);
      const rightKeyName = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "rightKey") ??
            findObjectProp(optsExpr, "rightColumn"),
          constStrings,
        )
        : readStringOrConst(expr.arguments[2], constStrings);
      const hasIndexHint = optsExpr !== undefined &&
        (findObjectProp(optsExpr, "indexHint") !== undefined ||
          findObjectProp(optsExpr, "useIndex") !== undefined);

      const leftKeySlot = resolveSlotId(upstream.relationSchema, leftKeyName);
      const rightKeySlot = resolveSlotId(
        rightMeta.relationSchema,
        rightKeyName,
      );

      if (insideDefineViewDepth === 0 && !hasIndexHint) {
        const leftCol = upstream.relationSchema?.columns.find((c) =>
          c.name === leftKeyName
        );
        const rightCol = rightMeta.relationSchema?.columns.find((c) =>
          c.name === rightKeyName
        );
        const leftIsPk = leftCol !== undefined &&
          upstream.relationSchema?.primaryKeyFieldUids.includes(
            leftCol.fieldUid,
          );
        const rightIsPk = rightCol !== undefined &&
          rightMeta.relationSchema?.primaryKeyFieldUids.includes(
            rightCol.fieldUid,
          );
        if (!leftIsPk && !rightIsPk) {
          addDiagnostic({
            code: "UNINDEXED_SCAN",
            severity: "cost-opt-in",
            file: options.file,
            line: lineOf(expr),
            message: `Join on non-primary-key keys ` +
              `(${leftKeyName ?? "?"}, ${rightKeyName ?? "?"}) without an ` +
              "index hint.",
          });
        }
      }

      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "inner_join",
        operatorId,
        leftInputId: upstream.operatorId,
        rightInputId: rightMeta.operatorId,
        leftKeySlot,
        rightKeySlot,
      });

      let joinedSchema = upstream.relationSchema;
      if (upstream.relationSchema && rightMeta.relationSchema) {
        const combinedCols: ColumnDescriptor[] = [];
        const usedNames = new Set<string>();
        for (const lCol of upstream.relationSchema.columns) {
          combinedCols.push({ ...lCol, slotId: combinedCols.length });
          usedNames.add(lCol.name);
        }
        for (const rCol of rightMeta.relationSchema.columns) {
          const colName = usedNames.has(rCol.name)
            ? `${rightMeta.relationSchema.name}_${rCol.name}`
            : rCol.name;
          combinedCols.push({
            ...rCol,
            slotId: combinedCols.length,
            name: colName,
          });
          usedNames.add(colName);
        }
        joinedSchema = {
          ...upstream.relationSchema,
          columns: combinedCols,
        };
      }

      const meta: OperatorMeta = {
        operatorId,
        baseRelationId: upstream.baseRelationId ??
          upstream.relationSchema?.relationId,
        relationSchema: joinedSchema,
        attachedAspectIds: [
          ...upstream.attachedAspectIds,
          ...rightMeta.attachedAspectIds,
        ],
        isBounded: upstream.isBounded && rightMeta.isBounded,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "withAspect" || method === "withAspects") {
      const firstArg = expr.arguments[0]
        ? unwrapExpression(expr.arguments[0])
        : undefined;
      const aspectExprs: ts.Expression[] = method === "withAspects" &&
          firstArg && ts.isArrayLiteralExpression(firstArg)
        ? Array.from(firstArg.elements)
        : (firstArg ? [firstArg] : []);

      const optsExpr = asObjectLiteral(expr.arguments[1]);
      const cardinality = readStringOrConst(
          findObjectProp(optsExpr, "cardinality"),
          constStrings,
        ) === "many"
        ? "many"
        : "one";
      const acceptScopeRaw = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "acceptScope"),
          constStrings,
        )
        : undefined;
      const acceptScope: AcceptScope = acceptScopeRaw === "spaceOwner" ||
          acceptScopeRaw === "anySpaceMember" ||
          acceptScopeRaw === "namedPrincipals"
        ? acceptScopeRaw
        : "currentUser";
      const rowMode: RowMode = optsExpr &&
          readStringOrConst(
              findObjectProp(optsExpr, "rowMode"),
              constStrings,
            ) === "cleared"
        ? "cleared"
        : "fail";
      const explicitCapSlot = optsExpr
        ? readNumberValue(findObjectProp(optsExpr, "leftCapSlot"))
        : undefined;
      const capColName = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "leftCapColumn") ??
            findObjectProp(optsExpr, "leftCap"),
          constStrings,
        )
        : undefined;
      const leftCapSlot = explicitCapSlot ?? resolveSlotId(
        upstream.relationSchema,
        capColName,
        upstream.relationSchema?.columns.find((c) => c.kind === "cap")
          ?.slotId ??
          0,
      );

      let currentMeta = upstream;
      for (const aspectExpr of aspectExprs) {
        const aspect = resolveRelationArg(aspectExpr);
        if (!aspect) continue;
        if (rowMode === "cleared" && aspect.skipPolicy === "forbidden") {
          addDiagnostic({
            code: "UNSAFE_SKIP_POLICY",
            severity: "error",
            file: options.file,
            line: lineOf(expr),
            message: `\`${method}\` requests \`rowMode: "cleared"\` on ` +
              `aspect \`${aspect.name}\` whose \`skipPolicy\` is ` +
              '`"forbidden"` (CFC §8.17).',
          });
        }
        const operatorId = `op_${nextOpId++}`;
        operators.push({
          kind: "left_aspect_join",
          operatorId,
          leftInputId: currentMeta.operatorId,
          statementRelationId: aspect.relationId,
          leftCapSlot,
          cardinality,
          acceptScope,
          rowMode,
        });
        currentMeta = {
          operatorId,
          baseRelationId: currentMeta.baseRelationId,
          relationSchema: currentMeta.relationSchema,
          attachedAspectIds: [
            ...currentMeta.attachedAspectIds,
            aspect.relationId,
          ],
          isBounded: currentMeta.isBounded,
          pendingSort: currentMeta.pendingSort,
        };
        operatorsById.set(operatorId, currentMeta);
      }
      return currentMeta;
    }

    if (
      method === "aggregate" ||
      method === "clearedAggregate" ||
      method === "count" ||
      method === "clearedCount" ||
      method === "sum"
    ) {
      const optsExpr = asObjectLiteral(expr.arguments[0]);
      const explicitRowMode = optsExpr
        ? readStringOrConst(findObjectProp(optsExpr, "rowMode"), constStrings)
        : undefined;
      const rowMode: RowMode = method === "clearedAggregate" ||
          method === "clearedCount" ||
          explicitRowMode === "cleared"
        ? "cleared"
        : "fail";

      checkClearedPolicy(upstream, rowMode, expr);

      const groupByNames = optsExpr
        ? readStringArray(findObjectProp(optsExpr, "groupBy"), constStrings)
        : [];
      const groupBySlots = groupByNames.map((name) =>
        resolveSlotId(upstream.relationSchema, name)
      );
      const opName = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "kind") ??
            findObjectProp(optsExpr, "aggKind") ??
            findObjectProp(optsExpr, "op"),
          constStrings,
        )
        : undefined;
      const aggKind: "count" | "sum_i64" | "sum_decimal128" =
        method === "sum" || opName === "sum_i64"
          ? "sum_i64"
          : opName === "sum_decimal128"
          ? "sum_decimal128"
          : "count";
      const explicitValSlot = optsExpr
        ? readNumberValue(findObjectProp(optsExpr, "valueSlot"))
        : undefined;
      const valColName = method === "sum"
        ? readStringOrConst(expr.arguments[0], constStrings)
        : (optsExpr
          ? readStringOrConst(
            findObjectProp(optsExpr, "valueColumn") ??
              findObjectProp(optsExpr, "value"),
            constStrings,
          )
          : undefined);
      const valueSlot = explicitValSlot ??
        (valColName !== undefined
          ? resolveSlotId(upstream.relationSchema, valColName)
          : undefined);

      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "aggregate",
        operatorId,
        inputId: upstream.operatorId,
        groupBySlots,
        aggKind,
        ...(valueSlot !== undefined ? { valueSlot } : {}),
        rowMode,
      });

      let aggSchema = upstream.relationSchema;
      if (upstream.relationSchema) {
        const aggCols: ColumnDescriptor[] = [];
        for (const gSlot of groupBySlots) {
          const srcCol = upstream.relationSchema.columns[gSlot];
          if (srcCol) {
            aggCols.push({ ...srcCol, slotId: aggCols.length });
          }
        }
        aggCols.push({
          slotId: aggCols.length,
          fieldUid: allocFieldUid(),
          name: aggKind === "count" ? "count" : "sum",
          kind: aggKind === "sum_decimal128" ? "decimal128" : "i64",
          nullable: false,
        });
        aggSchema = {
          ...upstream.relationSchema,
          columns: aggCols,
        };
      }

      const meta: OperatorMeta = {
        operatorId,
        baseRelationId: upstream.baseRelationId ??
          upstream.relationSchema?.relationId,
        relationSchema: aggSchema,
        attachedAspectIds: upstream.attachedAspectIds,
        isBounded: true,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "orderBy" || method === "sort") {
      const sortSpec = inferSortSpec(expr, upstream.relationSchema);
      return {
        ...upstream,
        pendingSort: {
          orderBySlot: sortSpec.orderBySlot,
          direction: sortSpec.direction,
          line: lineOf(expr),
        },
      };
    }

    if (method === "limit" || method === "slice") {
      let limitVal = 50;
      if (method === "limit") {
        limitVal = readNumberValue(expr.arguments[0]) ?? 50;
      } else {
        const startVal = readNumberValue(expr.arguments[0]) ?? 0;
        const endVal = readNumberValue(expr.arguments[1]);
        limitVal = endVal !== undefined
          ? Math.max(1, endVal - startVal)
          : Math.max(1, startVal || 50);
      }
      const sort = upstream.pendingSort ?? {
        orderBySlot: 0,
        direction: "asc" as const,
        line: lineOf(expr),
      };
      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "top_k",
        operatorId,
        inputId: upstream.operatorId,
        orderBySlot: sort.orderBySlot,
        direction: sort.direction,
        limit: limitVal,
      });
      const meta: OperatorMeta = {
        operatorId,
        baseRelationId: upstream.baseRelationId,
        relationSchema: upstream.relationSchema,
        attachedAspectIds: upstream.attachedAspectIds,
        isBounded: true,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "topK") {
      const optsExpr = asObjectLiteral(expr.arguments[0]);
      const colName = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "orderBy") ??
            findObjectProp(optsExpr, "column"),
          constStrings,
        )
        : readStringOrConst(expr.arguments[0], constStrings);
      const dirRaw = optsExpr
        ? readStringOrConst(findObjectProp(optsExpr, "direction"), constStrings)
        : readStringOrConst(expr.arguments[1], constStrings);
      const limitVal = optsExpr
        ? (readNumberValue(findObjectProp(optsExpr, "limit")) ?? 50)
        : (readNumberValue(expr.arguments[2]) ?? 50);

      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "top_k",
        operatorId,
        inputId: upstream.operatorId,
        orderBySlot: resolveSlotId(upstream.relationSchema, colName),
        direction: dirRaw === "desc" ? "desc" : "asc",
        limit: limitVal,
      });
      const meta: OperatorMeta = {
        operatorId,
        baseRelationId: upstream.baseRelationId,
        relationSchema: upstream.relationSchema,
        attachedAspectIds: upstream.attachedAspectIds,
        isBounded: true,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "distinct") {
      const keyNames = readStringArray(expr.arguments[0], constStrings);
      const keySlots = keyNames.length > 0
        ? keyNames.map((n) => resolveSlotId(upstream.relationSchema, n))
        : [0];
      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "distinct",
        operatorId,
        inputId: upstream.operatorId,
        keySlots,
      });

      let distinctSchema = upstream.relationSchema;
      if (upstream.relationSchema) {
        const distinctCols: ColumnDescriptor[] = [];
        for (const kSlot of keySlots) {
          const srcCol = upstream.relationSchema.columns[kSlot];
          if (srcCol) {
            distinctCols.push({ ...srcCol, slotId: distinctCols.length });
          }
        }
        if (distinctCols.length > 0) {
          distinctSchema = {
            ...upstream.relationSchema,
            columns: distinctCols,
          };
        }
      }

      const meta: OperatorMeta = {
        ...upstream,
        operatorId,
        relationSchema: distinctSchema,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    return undefined;
  };

  const lowerDefineHandlerCall = (
    call: ts.CallExpression,
    fallbackVarName?: string,
  ): HandlerManifest | undefined => {
    if (loweredBuilderCalls.has(call)) return undefined;
    loweredBuilderCalls.add(call);

    const firstArg = call.arguments[0];
    const secondArg = call.arguments[1];
    const explicitName = readStringOrConst(firstArg, constStrings);
    const manifestObj = explicitName !== undefined
      ? asObjectLiteral(secondArg)
      : asObjectLiteral(firstArg);
    const handlerName = explicitName ??
      (manifestObj
        ? readStringOrConst(findObjectProp(manifestObj, "name"), constStrings)
        : undefined) ??
      fallbackVarName ??
      `handler_${nextHandlerId++}`;

    const cb = extractCallback(call, localFunctions);
    if (!cb) return undefined;

    const params: HandlerParamDescriptor[] = [];
    const paramsExpr = manifestObj
      ? findObjectProp(manifestObj, "params")
      : undefined;
    if (paramsExpr) {
      const unwrappedParams = unwrapExpression(paramsExpr);
      if (ts.isArrayLiteralExpression(unwrappedParams)) {
        for (const el of unwrappedParams.elements) {
          const pObj = asObjectLiteral(el);
          if (!pObj) continue;
          const pName = readStringOrConst(
            findObjectProp(pObj, "name"),
            constStrings,
          );
          if (!pName) continue;
          const pKind = parseSsaValueType(
            readStringOrConst(findObjectProp(pObj, "kind"), constStrings),
          );
          const pOptional =
            readBooleanValue(findObjectProp(pObj, "optional")) ?? false;
          const systemBinding = parseSystemBinding(
            readStringOrConst(
              findObjectProp(pObj, "systemBinding"),
              constStrings,
            ),
          );
          params.push({
            name: pName,
            kind: pKind,
            optional: pOptional,
            ...(systemBinding !== undefined ? { systemBinding } : {}),
          });
        }
      }
    }

    const explicitReturnRaw = manifestObj
      ? readStringOrConst(
        findObjectProp(manifestObj, "returnType"),
        constStrings,
      )
      : undefined;
    const explicitReturnType = explicitReturnRaw !== undefined
      ? parseSsaValueType(explicitReturnRaw)
      : undefined;
    const explicitMaxFuel =
      (manifestObj
        ? readNumberValue(findObjectProp(manifestObj, "maxFuel"))
        : undefined) ?? DEFAULT_HANDLER_FUEL;

    const lowered = lowerCallback(cb, handlerName, "handler", call, {
      manifestParams: params,
      explicitReturnType,
      explicitMaxFuel,
    });
    if (!lowered) return undefined;
    const ssaFn = lowered.ssaFn;
    functionNames.set(handlerName, ssaFn.name);
    if (fallbackVarName) {
      functionNames.set(fallbackVarName, ssaFn.name);
    }

    let trustedSurface: HandlerManifest["trustedSurface"];
    const tsObj = manifestObj
      ? asObjectLiteral(findObjectProp(manifestObj, "trustedSurface"))
      : undefined;
    if (tsObj) {
      const surfaceId = readStringOrConst(
        findObjectProp(tsObj, "surfaceId"),
        constStrings,
      );
      const actionId = readStringOrConst(
        findObjectProp(tsObj, "actionId"),
        constStrings,
      );
      if (surfaceId && actionId) {
        trustedSurface = { surfaceId, actionId };
      }
    }

    const floorArr = manifestObj
      ? readStringArray(
        findObjectProp(manifestObj, "requiredIntegFloor"),
        constStrings,
      )
      : [];
    const requiredIntegFloor = floorArr.length > 0 ? floorArr : undefined;

    let adminMetaCheck: HandlerManifest["adminMetaCheck"];
    const adminObj = manifestObj
      ? asObjectLiteral(findObjectProp(manifestObj, "adminMetaCheck"))
      : undefined;
    if (adminObj) {
      const relExpr = findObjectProp(adminObj, "relation") ??
        findObjectProp(adminObj, "relationId");
      const relSchema = resolveRelationArg(relExpr);
      const relationId = relSchema?.relationId ?? readNumberValue(relExpr) ?? 1;
      const resolvedSchema = relSchema ?? relationsById.get(relationId);
      const metaKey =
        readStringOrConst(findObjectProp(adminObj, "metaKey"), constStrings) ??
          "admin";
      const slotExpr = findObjectProp(adminObj, "slot") ??
        findObjectProp(adminObj, "slotId");
      const slotNum = readNumberValue(slotExpr);
      const slotId = slotNum !== undefined ? slotNum : resolveSlotId(
        resolvedSchema,
        readStringOrConst(slotExpr, constStrings),
        0,
      );
      adminMetaCheck = { relationId, metaKey, slotId };
    }

    let spaceAccessCheck: HandlerManifest["spaceAccessCheck"];
    const accessObj = manifestObj
      ? asObjectLiteral(findObjectProp(manifestObj, "spaceAccessCheck"))
      : undefined;
    if (accessObj) {
      const relExpr = findObjectProp(accessObj, "memberRelation") ??
        findObjectProp(accessObj, "memberRelationId") ??
        findObjectProp(accessObj, "relation");
      const relSchema = resolveRelationArg(relExpr);
      const memberRelationId = relSchema?.relationId ??
        readNumberValue(relExpr) ?? 1;
      const resolvedSchema = relSchema ?? relationsById.get(memberRelationId);
      const roomIdParam = readStringOrConst(
        findObjectProp(accessObj, "roomIdParam"),
        constStrings,
      ) ?? "roomId";
      const slotExpr = findObjectProp(accessObj, "accessSlot") ??
        findObjectProp(accessObj, "accessSlotId") ??
        findObjectProp(accessObj, "slot");
      const slotNum = readNumberValue(slotExpr);
      const accessSlotId = slotNum !== undefined ? slotNum : resolveSlotId(
        resolvedSchema,
        readStringOrConst(slotExpr, constStrings),
        0,
      );
      const minLevelRaw = readStringOrConst(
        findObjectProp(accessObj, "minLevel"),
        constStrings,
      );
      const minLevel: "READ" | "WRITE" | "OWNER" =
        minLevelRaw === "OWNER" || minLevelRaw === "WRITE"
          ? minLevelRaw
          : "READ";
      spaceAccessCheck = {
        memberRelationId,
        roomIdParam,
        accessSlotId,
        minLevel,
      };
    }

    let authoredByTupleChecks: HandlerManifest["authoredByTupleChecks"];
    const authoredExpr = manifestObj
      ? findObjectProp(manifestObj, "authoredByTupleChecks")
      : undefined;
    if (authoredExpr) {
      const unwrappedAuth = unwrapExpression(authoredExpr);
      if (ts.isArrayLiteralExpression(unwrappedAuth)) {
        const checks: {
          readonly relationId: RelationId;
          readonly keyParam: string;
        }[] = [];
        for (const el of unwrappedAuth.elements) {
          const chkObj = asObjectLiteral(el);
          if (!chkObj) continue;
          const relExpr = findObjectProp(chkObj, "relation") ??
            findObjectProp(chkObj, "relationId");
          const relSchema = resolveRelationArg(relExpr);
          const relationId = relSchema?.relationId ??
            readNumberValue(relExpr) ?? 1;
          const keyParam = readStringOrConst(
            findObjectProp(chkObj, "keyParam"),
            constStrings,
          ) ?? "id";
          checks.push({ relationId, keyParam });
        }
        if (checks.length > 0) authoredByTupleChecks = checks;
      }
    }

    const ownerKeyParam = manifestObj
      ? readStringOrConst(
        findObjectProp(manifestObj, "ownerKeyParam"),
        constStrings,
      )
      : undefined;

    let representsCallerCheck: HandlerManifest["representsCallerCheck"];
    const repObj = manifestObj
      ? asObjectLiteral(findObjectProp(manifestObj, "representsCallerCheck"))
      : undefined;
    if (repObj) {
      const companionProfileSpace = readStringOrConst(
        findObjectProp(repObj, "companionProfileSpace"),
        constStrings,
      );
      if (companionProfileSpace) {
        representsCallerCheck = { companionProfileSpace };
      }
    }

    const manifest: HandlerManifest = {
      name: handlerName,
      ssaFunctionName: ssaFn.name,
      params,
      ...(trustedSurface !== undefined ? { trustedSurface } : {}),
      ...(requiredIntegFloor !== undefined ? { requiredIntegFloor } : {}),
      ...(adminMetaCheck !== undefined ? { adminMetaCheck } : {}),
      ...(spaceAccessCheck !== undefined ? { spaceAccessCheck } : {}),
      ...(authoredByTupleChecks !== undefined ? { authoredByTupleChecks } : {}),
      ...(ownerKeyParam !== undefined ? { ownerKeyParam } : {}),
      ...(representsCallerCheck !== undefined ? { representsCallerCheck } : {}),
    };
    handlers.push(manifest);
    return manifest;
  };

  const lowerDefineViewCall = (
    call: ts.CallExpression,
    fallbackVarName?: string,
  ): OperatorMeta | undefined => {
    if (loweredBuilderCalls.has(call)) {
      return fallbackVarName
        ? bindingOperators.get(fallbackVarName)
        : undefined;
    }
    loweredBuilderCalls.add(call);

    const firstName = readStringOrConst(call.arguments[0], constStrings);
    const hasExplicitName = firstName !== undefined &&
      call.arguments.length >= 2;
    const viewName = (hasExplicitName ? firstName : undefined) ??
      fallbackVarName ??
      `view_${nextViewId++}`;
    const queryArg = hasExplicitName ? call.arguments[1] : call.arguments[0];
    const specObj = asObjectLiteral(
      hasExplicitName ? call.arguments[2] : call.arguments[1],
    );
    if (!queryArg) return undefined;

    insideDefineViewDepth += 1;
    let queryMeta: OperatorMeta | undefined;
    try {
      queryMeta = lowerQueryExpr(queryArg, true);
    } finally {
      insideDefineViewDepth -= 1;
    }
    if (!queryMeta) return undefined;

    const baseRelationId = queryMeta.baseRelationId ??
      queryMeta.relationSchema?.relationId ??
      relations[0]?.relationId ??
      1;
    const explicitOutRel = specObj
      ? resolveRelationArg(findObjectProp(specObj, "outputRelation"))
      : undefined;
    const outputColumns = explicitOutRel?.columns ??
      queryMeta.relationSchema?.columns ??
      relationsById.get(baseRelationId)?.columns ??
      [];

    let keyLookupSlot: SlotId | undefined;
    if (specObj) {
      const slotExpr = findObjectProp(specObj, "keyLookupSlot");
      const slotNum = readNumberValue(slotExpr);
      if (slotNum !== undefined) {
        keyLookupSlot = slotNum;
      } else {
        const keyColName = readStringOrConst(
          findObjectProp(specObj, "keyLookupColumn") ?? slotExpr,
          constStrings,
        );
        if (keyColName !== undefined) {
          keyLookupSlot = outputColumns.find((c) =>
            c.name === keyColName
          )?.slotId ??
            resolveSlotId(relationsById.get(baseRelationId), keyColName, 0);
        }
      }
    }

    let companionProfileSlots: ViewManifest["companionProfileSlots"];
    const compExpr = specObj
      ? findObjectProp(specObj, "companionProfileSlots")
      : undefined;
    if (compExpr) {
      const unwrappedComp = unwrapExpression(compExpr);
      if (ts.isArrayLiteralExpression(unwrappedComp)) {
        const parsedComp: {
          readonly didOrCapSlot: SlotId;
          readonly targetPrefix: string;
        }[] = [];
        for (const el of unwrappedComp.elements) {
          const elObj = asObjectLiteral(el);
          if (!elObj) continue;
          const slotExpr = findObjectProp(elObj, "didOrCapSlot") ??
            findObjectProp(elObj, "slot");
          const slotNum = readNumberValue(slotExpr);
          let didOrCapSlot = slotNum ?? 0;
          if (slotNum === undefined) {
            const colName = readStringOrConst(
              findObjectProp(elObj, "didOrCapColumn") ??
                findObjectProp(elObj, "column") ??
                slotExpr,
              constStrings,
            );
            if (colName !== undefined) {
              didOrCapSlot = outputColumns.find((c) =>
                c.name === colName
              )?.slotId ?? 0;
            }
          }
          const targetPrefix = readStringOrConst(
            findObjectProp(elObj, "targetPrefix") ??
              findObjectProp(elObj, "prefix"),
            constStrings,
          ) ?? "author";
          parsedComp.push({ didOrCapSlot, targetPrefix });
        }
        if (parsedComp.length > 0) {
          companionProfileSlots = parsedComp;
        }
      }
    }

    views.push({
      name: viewName,
      rootOperatorId: queryMeta.operatorId,
      baseRelationId,
      outputColumns,
      ...(keyLookupSlot !== undefined ? { keyLookupSlot } : {}),
      ...(companionProfileSlots !== undefined ? { companionProfileSlots } : {}),
    });

    const boundedMeta: OperatorMeta = {
      ...queryMeta,
      baseRelationId,
      isBounded: true,
    };
    operatorsById.set(boundedMeta.operatorId, boundedMeta);
    bindingOperators.set(viewName, boundedMeta);
    if (fallbackVarName) {
      bindingOperators.set(fallbackVarName, boundedMeta);
    }
    return boundedMeta;
  };

  const hasDeclarativeHandlerInside = (root: ts.Node): boolean => {
    let found = false;
    const scan = (n: ts.Node): void => {
      if (found) return;
      if (ts.isCallExpression(n) && ts.isIdentifier(n.expression)) {
        const name = n.expression.text;
        if (
          name === "defineHandler" ||
          name === "defineRule" ||
          name === "Rule"
        ) {
          found = true;
          return;
        }
      }
      ts.forEachChild(n, scan);
    };
    scan(root);
    return found;
  };

  const hasTopLevelReactiveWrite = (fn: FunctionLike): boolean => {
    if (!fn.body) return false;
    let found = false;
    const scan = (n: ts.Node): void => {
      if (found) return;
      if (ts.isJsxAttribute(n) && /^on([A-Z]|cf-|-)/.test(n.name.getText())) {
        return;
      }
      if (
        n !== fn.body &&
        ts.isCallExpression(n) &&
        ts.isIdentifier(n.expression)
      ) {
        const callee = n.expression.text;
        if (
          callee === "defineHandler" ||
          callee === "defineRule" ||
          callee === "Rule" ||
          callee === "handler" ||
          callee === "action" ||
          callee === "computed" ||
          callee === "lift" ||
          callee === "derive" ||
          callee === "pattern"
        ) {
          return;
        }
      }
      if (
        ts.isCallExpression(n) &&
        ts.isPropertyAccessExpression(n.expression)
      ) {
        const method = n.expression.name.text;
        if (
          method === "set" ||
          method === "push" ||
          method === "update" ||
          method === "send"
        ) {
          found = true;
          return;
        }
      }
      ts.forEachChild(n, scan);
    };
    scan(fn.body);
    return found;
  };

  const lowerStatementsAndBindings = (node: ts.Node): void => {
    if (
      ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) &&
      node.initializer
    ) {
      const varName = node.name.text;
      const init = unwrapExpression(node.initializer);

      if (ts.isCallExpression(init) && ts.isIdentifier(init.expression)) {
        const callee = init.expression.text;
        if (callee === "defineHandler") {
          lowerDefineHandlerCall(init, varName);
          return;
        }
        if (callee === "defineView") {
          lowerDefineViewCall(init, varName);
          return;
        }
      }

      const queryMeta = lowerQueryExpr(init);
      if (queryMeta) {
        if (queryMeta.pendingSort) {
          addDiagnostic({
            code: "UNBOUNDED_RESULT",
            severity: "cost-opt-in",
            file: options.file,
            line: queryMeta.pendingSort.line,
            message: `Full-table sort on \`${varName}\` has no \`.limit()\` ` +
              "or `.topK()` bound.",
          });
        }
        bindingOperators.set(varName, queryMeta);
        return;
      }

      if (ts.isCallExpression(init) && ts.isIdentifier(init.expression)) {
        const callee = init.expression.text;
        if (callee === "wish") {
          const arg0 = asObjectLiteral(init.arguments[0]);
          const query = arg0
            ? readStringValue(findObjectProp(arg0, "query"))
            : readStringValue(init.arguments[0]);
          if (query) {
            registerWishCapability(varName, query);
          }
          return;
        }
        if (callee === "computed" || callee === "lift" || callee === "derive") {
          const cb = extractCallback(init, localFunctions);
          if (cb && cb.body) {
            let innerQuery: OperatorMeta | undefined;
            if (!ts.isBlock(cb.body)) {
              innerQuery = lowerQueryExpr(cb.body, true);
            } else {
              for (const stmt of cb.body.statements) {
                if (ts.isVariableStatement(stmt)) {
                  for (const decl of stmt.declarationList.declarations) {
                    if (
                      ts.isIdentifier(decl.name) &&
                      decl.initializer
                    ) {
                      const localMeta = lowerQueryExpr(decl.initializer, true);
                      if (localMeta) {
                        bindingOperators.set(decl.name.text, localMeta);
                      }
                    }
                  }
                } else if (ts.isReturnStatement(stmt) && stmt.expression) {
                  innerQuery = lowerQueryExpr(stmt.expression, true);
                }
              }
            }
            if (innerQuery) {
              if (innerQuery.pendingSort) {
                addDiagnostic({
                  code: "UNBOUNDED_RESULT",
                  severity: "cost-opt-in",
                  file: options.file,
                  line: innerQuery.pendingSort.line,
                  message: `Full-table sort in \`${varName}\` has no ` +
                    "`.limit()` or `.topK()` bound.",
                });
              }
              bindingOperators.set(varName, innerQuery);
              return;
            }
            const lowered = lowerCallback(
              cb,
              varName,
              callee as CallbackKind,
              init,
              { defaultTupleSchema: relations[0] },
            );
            if (lowered) {
              functionNames.set(varName, lowered.ssaFn.name);
            }
          }
          return;
        }
        if (callee === "handler" || callee === "action") {
          const cb = extractCallback(init, localFunctions);
          if (cb) {
            const lowered = lowerCallback(
              cb,
              varName,
              callee as CallbackKind,
              init,
            );
            if (lowered) {
              functionNames.set(varName, lowered.ssaFn.name);
            }
          }
          return;
        }
      }
    }

    if (
      ts.isPropertyAssignment(node) &&
      (ts.isIdentifier(node.name) || ts.isStringLiteral(node.name))
    ) {
      const propName = node.name.text;
      const propInit = unwrapExpression(node.initializer);
      if (
        ts.isCallExpression(propInit) &&
        ts.isIdentifier(propInit.expression)
      ) {
        const callee = propInit.expression.text;
        if (callee === "defineHandler") {
          lowerDefineHandlerCall(propInit, propName);
          return;
        }
        if (callee === "defineView") {
          lowerDefineViewCall(propInit, propName);
          return;
        }
        if (
          (callee === "handler" || callee === "action") &&
          !functionNames.has(propName)
        ) {
          const cb = extractCallback(propInit, localFunctions);
          if (cb) {
            const lowered = lowerCallback(
              cb,
              propName,
              callee as CallbackKind,
              propInit,
            );
            if (lowered) {
              functionNames.set(propName, lowered.ssaFn.name);
            }
          }
          return;
        }
      }
    }

    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const callee = node.expression.text;
      if (callee === "defineHandler") {
        lowerDefineHandlerCall(node);
        return;
      }
      if (callee === "defineView") {
        lowerDefineViewCall(node);
        return;
      }
      if (callee === "Rule" || callee === "defineRule") {
        lowerRuleCall(node);
        return;
      }
      if (callee === "pattern") {
        const cb = extractCallback(node, localFunctions);
        if (cb) {
          const verdict = classifyCallback(cb, "pattern");
          if (verdict.classification === "reactive-write-refactor") {
            const realViolation = !hasDeclarativeHandlerInside(cb) ||
              hasTopLevelReactiveWrite(cb);
            if (realViolation) {
              addDiagnostic({
                code: "REACTIVE_WRITE_FORBIDDEN",
                severity: "error",
                file: options.file,
                line: lineOf(node),
                message: `Pattern body performs reactive write (${
                  verdict.reason ?? "reactive-write"
                }).`,
              });
            }
          } else if (
            verdict.classification === "legacy-compartment" &&
            !hasDeclarativeHandlerInside(cb)
          ) {
            emitLegacy(cb, verdict.reason ?? "legacy-js", node);
          }
        }
      }
    }

    if (
      ts.isJsxElement(node) ||
      ts.isJsxSelfClosingElement(node) ||
      ts.isJsxFragment(node)
    ) {
      lowerJsxSubtree(node);
      return;
    }

    ts.forEachChild(node, lowerStatementsAndBindings);
  };

  const lowerRuleCall = (call: ts.CallExpression): void => {
    const firstArg = call.arguments[0];
    const secondArg = call.arguments[1];
    const explicitId = readStringValue(firstArg);
    const configObj = asObjectLiteral(secondArg) ?? asObjectLiteral(firstArg);
    if (!configObj) return;

    const ruleId = explicitId ??
      readStringValue(
        findObjectProp(configObj, "ruleId") ?? findObjectProp(configObj, "id"),
      ) ??
      `rule_${nextRuleId++}`;
    const sponsorDid =
      readStringValue(findObjectProp(configObj, "sponsorDid")) ??
        defaultSponsorDid;
    const triggerExpr = findObjectProp(configObj, "trigger") ??
      findObjectProp(configObj, "triggerSourceId");
    let triggerSourceId = readStringValue(triggerExpr) ?? "";
    if (!triggerSourceId && triggerExpr) {
      const unwrapped = unwrapExpression(triggerExpr);
      if (ts.isIdentifier(unwrapped)) {
        triggerSourceId = bindingOperators.get(unwrapped.text)?.operatorId ??
          (relationsByName.get(unwrapped.text)
            ? `rel:${relationsByName.get(unwrapped.text)!.relationId}`
            : unwrapped.text);
      }
    }
    const wakeModeRaw = readStringValue(findObjectProp(configObj, "wakeMode"));
    const wakeMode = wakeModeRaw === "on_event" ? "on_event" : "coalesce";
    const maxHops = Math.min(
      MAX_RULE_HOPS,
      Math.max(1, readNumberValue(findObjectProp(configObj, "maxHops")) ?? 4),
    );
    const fuelBudgetPerWindow =
      readNumberValue(findObjectProp(configObj, "fuelBudgetPerWindow")) ??
        10_000;

    let handlerFn = `rule_handler_${ruleId}`;
    const handlerProp = findObjectProp(configObj, "handler") ??
      findObjectProp(configObj, "handlerFn");
    if (handlerProp) {
      const unwrapped = unwrapExpression(handlerProp);
      const strName = readStringValue(unwrapped);
      if (strName) {
        handlerFn = strName;
      } else if (ts.isIdentifier(unwrapped)) {
        handlerFn = functionNames.get(unwrapped.text) ?? unwrapped.text;
      } else if (
        ts.isArrowFunction(unwrapped) ||
        ts.isFunctionExpression(unwrapped)
      ) {
        const lowered = lowerCallback(unwrapped, handlerFn, "handler", call);
        if (lowered) handlerFn = lowered.ssaFn.name;
      }
    }

    rules.push({
      ruleId,
      sponsorDid,
      triggerSourceId,
      wakeMode,
      handlerFn,
      maxHops,
      fuelBudgetPerWindow,
    });
  };

  const lowerJsxSubtree = (
    node: ts.JsxElement | ts.JsxSelfClosingElement | ts.JsxFragment,
  ): void => {
    const trustedNodes: (ts.JsxElement | ts.JsxSelfClosingElement)[] = [];
    const seenTrusted = new Set<ts.Node>();

    const hasReviewedUiAttr = (
      attrs: ts.JsxAttributes,
    ): boolean => {
      for (const attr of attrs.properties) {
        if (!ts.isJsxAttribute(attr)) continue;
        const attrName = attr.name.getText(sourceFile);
        if (
          attrName === "data-ui-pattern" ||
          attrName === "data-ui-event-integrity" ||
          attrName === "data-ui-action"
        ) {
          return true;
        }
      }
      return false;
    };

    const findTrusted = (cur: ts.Node): void => {
      if (ts.isJsxElement(cur)) {
        const tag = cur.openingElement.tagName.getText(sourceFile);
        if (
          tag === "TrustedSurface" ||
          hasReviewedUiAttr(cur.openingElement.attributes)
        ) {
          if (!seenTrusted.has(cur)) {
            seenTrusted.add(cur);
            trustedNodes.push(cur);
          }
          if (tag === "TrustedSurface") return;
        }
      } else if (ts.isJsxSelfClosingElement(cur)) {
        const tag = cur.tagName.getText(sourceFile);
        if (tag === "TrustedSurface" || hasReviewedUiAttr(cur.attributes)) {
          if (!seenTrusted.has(cur)) {
            seenTrusted.add(cur);
            trustedNodes.push(cur);
          }
          if (tag === "TrustedSurface") return;
        }
      }
      ts.forEachChild(cur, findTrusted);
    };
    findTrusted(node);

    const resolveAttrString = (
      attr: ts.JsxAttribute,
    ): string | undefined => {
      if (!attr.initializer) return undefined;
      if (ts.isStringLiteral(attr.initializer)) {
        return attr.initializer.text;
      }
      if (
        ts.isJsxExpression(attr.initializer) &&
        attr.initializer.expression
      ) {
        const unwrapped = unwrapExpression(attr.initializer.expression);
        if (ts.isStringLiteral(unwrapped)) return unwrapped.text;
        if (ts.isIdentifier(unwrapped)) {
          return constStrings.get(unwrapped.text) ?? unwrapped.text;
        }
      }
      return undefined;
    };

    const emitSurface = (
      root: ts.JsxElement | ts.JsxSelfClosingElement | ts.JsxFragment,
      trusted: boolean,
      includeWishEdges: boolean,
    ): void => {
      let explicitSourceOpId = "";
      let explicitSurfaceId = "";
      let fallbackActionSurfaceId = "";
      if (!ts.isJsxFragment(root)) {
        const attrs = ts.isJsxElement(root)
          ? root.openingElement.attributes
          : root.attributes;
        for (const attr of attrs.properties) {
          if (!ts.isJsxAttribute(attr) || !attr.initializer) continue;
          const attrName = attr.name.getText(sourceFile);
          if (
            attrName === "id" ||
            attrName === "surfaceId" ||
            attrName === "data-ui-pattern" ||
            attrName === "data-ui-event-integrity"
          ) {
            const resolved = resolveAttrString(attr);
            if (resolved) explicitSurfaceId = resolved;
          } else if (attrName === "data-ui-action") {
            const resolved = resolveAttrString(attr);
            if (resolved) fallbackActionSurfaceId = resolved;
          } else if (
            (attrName === "source" || attrName === "data") &&
            ts.isJsxExpression(attr.initializer) &&
            attr.initializer.expression
          ) {
            const id = unwrapExpression(attr.initializer.expression);
            if (ts.isIdentifier(id)) {
              explicitSourceOpId = bindingOperators.get(id.text)?.operatorId ??
                "";
            }
          }
        }
      }

      const surfaceId = explicitSurfaceId ||
        fallbackActionSurfaceId ||
        `surface_${nextSurfaceId++}`;
      const lowerer = new JsxSurfaceLowerer(
        sourceFile,
        bindingOperators,
        relationsByName,
      );
      const { manifest, referencedOperators } = lowerer.lower(
        root,
        surfaceId,
        trusted,
        explicitSourceOpId,
      );

      const mergedCompanions = [...manifest.firstScreenCompanionEdges];
      if (includeWishEdges) {
        for (const edge of wishCompanionEdges) {
          if (
            !mergedCompanions.some((existing) =>
              existing.edgeName === edge.edgeName
            )
          ) {
            mergedCompanions.push(edge);
          }
        }
      }
      surfaces.push({
        ...manifest,
        firstScreenCompanionEdges: mergedCompanions,
      });

      const seenOps = new Set<string>();
      const checkOpIds: {
        readonly operatorId: string;
        readonly line: number;
      }[] = [];
      if (explicitSourceOpId) {
        checkOpIds.push({
          operatorId: explicitSourceOpId,
          line: lineOf(root),
        });
      }
      for (const ref of referencedOperators) {
        checkOpIds.push(ref);
      }

      for (const ref of checkOpIds) {
        if (seenOps.has(ref.operatorId)) continue;
        seenOps.add(ref.operatorId);
        const meta = operatorsById.get(ref.operatorId);
        if (meta && !meta.isBounded) {
          addDiagnostic({
            code: "UNBOUNDED_RESULT",
            severity: "cost-opt-in",
            file: options.file,
            line: ref.line,
            message: `UI surface \`${surfaceId}\` renders unbounded ` +
              `operator \`${ref.operatorId}\` without \`.topK()\` or ` +
              "`.limit()`.",
          });
        }
      }
    };

    const rootTag = ts.isJsxElement(node)
      ? node.openingElement.tagName.getText(sourceFile)
      : ts.isJsxSelfClosingElement(node)
      ? node.tagName.getText(sourceFile)
      : "";
    const isCfRootTag = CF_KNOWN_UI_TAGS.has(rootTag);

    if (trustedNodes.length > 0) {
      for (const trustedNode of trustedNodes) {
        const isRootNode = trustedNode === node;
        emitSurface(trustedNode, true, isRootNode);
      }
      const isRootTrusted = !ts.isJsxFragment(node) &&
        trustedNodes.includes(node);
      if (!isRootTrusted) {
        emitSurface(node, isCfRootTag, true);
      }
    } else {
      emitSurface(node, isCfRootTag, true);
    }
  };

  lowerStatementsAndBindings(sourceFile);

  const bundlePayload = {
    patternName,
    pieceCodeEpoch,
    executionProfileCid,
    relations,
    operators,
    functions,
    handlers,
    views,
    surfaces,
    rules,
    legacyNodes,
    diagnostics,
  };
  const canonicalJson = JSON.stringify(
    bundlePayload,
    (_key, value) => typeof value === "bigint" ? `${value}n` : value,
  );
  const digest = blake3(new TextEncoder().encode(canonicalJson));
  const planHash: ContentDigest = `blake3:${bytesToHex(digest)}`;

  return {
    planHash,
    ...bundlePayload,
  };
}

/**
 * Helper for `compilePatternSource()`, which collects constant string
 * bindings (e.g. `CHAT_SEND_SURFACE = "ChatSendSurface"`) so JSX surface
 * attributes and manifests referencing them resolve deterministically.
 */
function collectConstStrings(sourceFile: ts.SourceFile): Map<string, string> {
  const result = new Map<string, string>();
  const visit = (node: ts.Node): void => {
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.initializer &&
      node.parent &&
      ts.isVariableDeclarationList(node.parent) &&
      (node.parent.flags & ts.NodeFlags.Const) !== 0
    ) {
      const unwrapped = unwrapExpression(node.initializer);
      if (
        ts.isStringLiteral(unwrapped) ||
        ts.isNoSubstitutionTemplateLiteral(unwrapped)
      ) {
        result.set(node.name.text, unwrapped.text);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return result;
}

/**
 * Helper for `compilePatternSource()`, which collects module-level `const`
 * scalar literals so references inside `TypedSSA` kernels and handlers resolve
 * deterministically.
 */
function collectConstScalars(
  sourceFile: ts.SourceFile,
): Map<string, ConstScalarValue> {
  const result = new Map<string, ConstScalarValue>();
  for (const stmt of sourceFile.statements) {
    if (!ts.isVariableStatement(stmt)) continue;
    if ((stmt.declarationList.flags & ts.NodeFlags.Const) === 0) continue;
    for (const decl of stmt.declarationList.declarations) {
      if (!ts.isIdentifier(decl.name) || !decl.initializer) continue;
      const val = readScalarLiteral(decl.initializer, result);
      if (val !== undefined) {
        result.set(decl.name.text, val);
      }
    }
  }
  return result;
}

/**
 * Helper for `compilePatternSource()`, which unwraps Common Fabric type
 * wrappers (`Writable`, `PerSpace`, `Default`, `OwnerProtectedProfileWrite`,
 * `Statement`, etc.) while recording ownership and statement policy markers.
 */
function unwrapCfType(
  typeNode: ts.TypeNode | undefined,
  aliases: ReadonlyMap<string, ts.TypeNode>,
  visited = new Set<string>(),
): UnwrappedCfType {
  if (!typeNode) {
    return {
      innerNode: undefined,
      ownerProtected: false,
      isStatement: false,
      skipPolicy: "forbidden",
      isSessionScoped: false,
      isStream: false,
    };
  }

  if (ts.isParenthesizedTypeNode(typeNode)) {
    return unwrapCfType(typeNode.type, aliases, visited);
  }

  if (ts.isUnionTypeNode(typeNode)) {
    const candidates: ts.TypeNode[] = [];
    for (const member of typeNode.types) {
      if (
        member.kind === ts.SyntaxKind.UndefinedKeyword ||
        member.kind === ts.SyntaxKind.NullKeyword ||
        (ts.isLiteralTypeNode(member) &&
          member.literal.kind === ts.SyntaxKind.NullKeyword)
      ) {
        continue;
      }
      if (
        ts.isTypeReferenceNode(member) &&
        member.typeName.getText() === "Default"
      ) {
        continue;
      }
      candidates.push(member);
    }
    if (candidates.length >= 1) {
      let ownerProtected = false;
      let isStatement = false;
      let skipPolicy: SkipPolicy = "forbidden";
      let isSessionScoped = false;
      let isStream = false;
      let primaryInner: ts.TypeNode | undefined = candidates[0];
      for (const candidate of candidates) {
        const sub = unwrapCfType(candidate, aliases, visited);
        ownerProtected = ownerProtected || sub.ownerProtected;
        isStatement = isStatement || sub.isStatement;
        if (sub.skipPolicy === "audited") skipPolicy = "audited";
        isSessionScoped = isSessionScoped || sub.isSessionScoped;
        isStream = isStream || sub.isStream;
        if (candidate === candidates[0]) primaryInner = sub.innerNode;
      }
      return {
        innerNode: primaryInner,
        ownerProtected,
        isStatement,
        skipPolicy,
        isSessionScoped,
        isStream,
      };
    }
    return {
      innerNode: typeNode,
      ownerProtected: false,
      isStatement: false,
      skipPolicy: "forbidden",
      isSessionScoped: false,
      isStream: false,
    };
  }

  if (ts.isTypeReferenceNode(typeNode)) {
    const refName = typeNode.typeName.getText();
    if (refName === "Stream") {
      return {
        innerNode: typeNode.typeArguments?.[0],
        ownerProtected: false,
        isStatement: false,
        skipPolicy: "forbidden",
        isSessionScoped: false,
        isStream: true,
      };
    }
    if (refName === "PerSession") {
      return {
        innerNode: typeNode.typeArguments?.[0],
        ownerProtected: false,
        isStatement: false,
        skipPolicy: "forbidden",
        isSessionScoped: true,
        isStream: false,
      };
    }
    if (refName === "Statement" || refName === "AuditedSkip") {
      const inner = typeNode.typeArguments?.[0]
        ? unwrapCfType(typeNode.typeArguments[0], aliases, visited)
        : undefined;
      return {
        innerNode: inner?.innerNode ?? typeNode.typeArguments?.[0],
        ownerProtected: inner?.ownerProtected ?? false,
        isStatement: true,
        skipPolicy: "audited",
        isSessionScoped: inner?.isSessionScoped ?? false,
        isStream: inner?.isStream ?? false,
      };
    }
    if (CF_OWNER_PROTECTED_WRAPPERS.has(refName)) {
      const inner = typeNode.typeArguments?.[0]
        ? unwrapCfType(typeNode.typeArguments[0], aliases, visited)
        : undefined;
      return {
        innerNode: inner?.innerNode ?? typeNode.typeArguments?.[0],
        ownerProtected: true,
        isStatement: inner?.isStatement ?? false,
        skipPolicy: inner?.skipPolicy ?? "forbidden",
        isSessionScoped: inner?.isSessionScoped ?? false,
        isStream: inner?.isStream ?? false,
      };
    }
    if (CF_TRANSPARENT_WRAPPERS.has(refName) && typeNode.typeArguments?.[0]) {
      return unwrapCfType(typeNode.typeArguments[0], aliases, visited);
    }
    if (aliases.has(refName) && !visited.has(refName)) {
      const nextVisited = new Set(visited);
      nextVisited.add(refName);
      return unwrapCfType(aliases.get(refName), aliases, nextVisited);
    }
  }

  return {
    innerNode: typeNode,
    ownerProtected: false,
    isStatement: false,
    skipPolicy: "forbidden",
    isSessionScoped: false,
    isStream: false,
  };
}

/**
 * Helper for `compilePatternSource()`, which collects `interface` and `type`
 * declarations in `sourceFile` for schema field and wrapper resolution.
 */
function collectTypeSpecs(sourceFile: ts.SourceFile): {
  readonly specs: Map<string, readonly TypeFieldSpec[]>;
  readonly aliases: Map<string, ts.TypeNode>;
} {
  const specs = new Map<string, readonly TypeFieldSpec[]>();
  const aliases = new Map<string, ts.TypeNode>();
  const pendingExtends: {
    readonly name: string;
    readonly own: TypeFieldSpec[];
    readonly parents: string[];
  }[] = [];

  const extractMembers = (
    members: ts.NodeArray<ts.TypeElement>,
  ): TypeFieldSpec[] => {
    const fields: TypeFieldSpec[] = [];
    for (const member of members) {
      if (ts.isPropertySignature(member) && member.name) {
        const name = ts.isIdentifier(member.name)
          ? member.name.text
          : ts.isStringLiteral(member.name)
          ? member.name.text
          : undefined;
        if (!name) continue;
        const { kind, nullable } = typeNodeToColumn(member.type);
        fields.push({
          name,
          kind,
          nullable: nullable || member.questionToken !== undefined,
          typeNode: member.type,
        });
      }
    }
    return fields;
  };

  const visit = (node: ts.Node): void => {
    if (ts.isInterfaceDeclaration(node)) {
      const own = extractMembers(node.members);
      const parents: string[] = [];
      for (const clause of node.heritageClauses ?? []) {
        for (const expr of clause.types) {
          parents.push(expr.expression.getText(sourceFile));
        }
      }
      specs.set(node.name.text, own);
      if (parents.length > 0) {
        pendingExtends.push({ name: node.name.text, own, parents });
      }
    } else if (ts.isTypeAliasDeclaration(node)) {
      aliases.set(node.name.text, node.type);
      if (ts.isTypeLiteralNode(node.type)) {
        specs.set(node.name.text, extractMembers(node.type.members));
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);

  for (const entry of pendingExtends) {
    const merged: TypeFieldSpec[] = [];
    const seen = new Set<string>();
    for (const parent of entry.parents) {
      for (const field of specs.get(parent) ?? []) {
        if (!seen.has(field.name)) {
          seen.add(field.name);
          merged.push(field);
        }
      }
    }
    for (const field of entry.own) {
      if (!seen.has(field.name)) {
        seen.add(field.name);
        merged.push(field);
      }
    }
    specs.set(entry.name, merged);
  }

  return { specs, aliases };
}

/**
 * Helper for `compilePatternSource()`, which resolves a type argument node into
 * concrete column field specs.
 */
function resolveTypeFields(
  typeNode: ts.TypeNode,
  typeSpecs: ReadonlyMap<string, readonly TypeFieldSpec[]>,
  typeAliases?: ReadonlyMap<string, ts.TypeNode>,
  visited = new Set<string>(),
): readonly TypeFieldSpec[] {
  if (ts.isParenthesizedTypeNode(typeNode)) {
    return resolveTypeFields(typeNode.type, typeSpecs, typeAliases, visited);
  }
  if (ts.isTypeReferenceNode(typeNode)) {
    const refName = typeNode.typeName.getText();
    const direct = typeSpecs.get(refName);
    if (direct && direct.length > 0) return direct;
    if (typeAliases?.has(refName) && !visited.has(refName)) {
      const nextVisited = new Set(visited);
      nextVisited.add(refName);
      return resolveTypeFields(
        typeAliases.get(refName)!,
        typeSpecs,
        typeAliases,
        nextVisited,
      );
    }
    if (
      CF_TRANSPARENT_WRAPPERS.has(refName) &&
      typeNode.typeArguments &&
      typeNode.typeArguments.length > 0
    ) {
      return resolveTypeFields(
        typeNode.typeArguments[0],
        typeSpecs,
        typeAliases,
        visited,
      );
    }
    return direct ?? [];
  }
  if (ts.isIntersectionTypeNode(typeNode)) {
    const combined: TypeFieldSpec[] = [];
    const seen = new Set<string>();
    for (const part of typeNode.types) {
      for (
        const field of resolveTypeFields(part, typeSpecs, typeAliases, visited)
      ) {
        if (!seen.has(field.name)) {
          seen.add(field.name);
          combined.push(field);
        }
      }
    }
    return combined;
  }
  if (ts.isTypeLiteralNode(typeNode)) {
    const fields: TypeFieldSpec[] = [];
    for (const member of typeNode.members) {
      if (
        ts.isPropertySignature(member) && member.name &&
        ts.isIdentifier(member.name)
      ) {
        const { kind, nullable } = typeNodeToColumn(member.type);
        fields.push({
          name: member.name.text,
          kind,
          nullable: nullable || member.questionToken !== undefined,
          typeNode: member.type,
        });
      }
    }
    return fields;
  }
  return [];
}
