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
  AggregateMeasureSpec,
  CapabilityRef,
  ColumnDescriptor,
  ColumnKind,
  CompileDiagnostic,
  ConfClassId,
  ConfClassSpec,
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
  UiActionSpec,
  UiCondExpr,
  UiNode,
  UiSurfaceManifest,
  UiValueExpr,
  ViewManifest,
  WishBindingSpec,
} from "../types.ts";
import {
  type CallbackKind,
  classifyCallback,
  collectLocalFunctions,
  extractCallback,
  type FunctionLike,
  unwrapExpression,
} from "./census.ts";
import { verifySsaFunctionReference } from "../vm/reference-interpreter.ts";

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
]);

const CF_UNSUPPORTED_POLICY_WRAPPERS = new Set([
  "Cfc",
  "RequiresIntegrity",
  "Confidential",
  "WritePolicyAnyOf",
  "TrustedActionWrite",
]);

const CF_OWNER_PROTECTED_WRAPPERS = new Set([
  "WriteAuthorizedBy",
  "RepresentsCurrentUser",
  "AuthoredByCurrentUser",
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
  "cf-select",
  "cf-button",
  "cf-avatar",
  "cf-badge",
  "cf-chip",
  "cf-checkbox",
  "cf-each",
  "cf-markdown",
  "cf-vscroll",
  "cf-vstack",
  "cf-hstack",
]);

const UI_BINDABLE_INPUT_TAGS = new Set([
  "input",
  "textarea",
  "select",
  "cf-input",
  "cf-textarea",
  "cf-select",
  "cf-submit-input",
  "cf-message-input",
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
  readonly unsupportedPolicyWrapper?: string;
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

interface SynthesizeObjectTupleOptions {
  readonly relationId: RelationId;
  readonly relationName: string;
  readonly allocFieldUid: () => FieldUid;
  readonly defaultTupleSchema?: RelationSchema;
}

interface LowerFunctionOptions {
  readonly defaultTupleSchema?: RelationSchema;
  readonly manifestParams?: readonly HandlerParamDescriptor[];
  readonly viewKernelParams?: readonly HandlerParamDescriptor[];
  readonly viewEnvIdentName?: string;
  readonly viewEnvAliases?: ReadonlyMap<string, string>;
  readonly synthesizeObjectReturn?: SynthesizeObjectTupleOptions;
  readonly explicitReturnType?: SsaValueType;
  readonly explicitMaxFuel?: number;
  readonly coerceReturnToBool?: boolean;
  readonly omitTupleArgForViewKernel?: boolean;
  readonly trailingReturnExpr?: ts.Expression;
  readonly stripReturnedUtf8Prefix?: string;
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
      name === "CapHandle" ||
      name === "Writable" ||
      name === "Cell" ||
      name === "ReadonlyCell" ||
      (name.endsWith("Cell") && name.length > 4)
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
 * Helper for `compilePatternSource()`, which returns whether a TypeScript
 * numeric literal token was written with a decimal point or exponent (`2.0`,
 * `1.5`, `1e3`) and should therefore lower as `f64` rather than `i64`.
 */
function isFloatNumericLiteral(lit: ts.NumericLiteral): boolean {
  const raw = lit.pos >= 0 && lit.getSourceFile() !== undefined
    ? lit.getText()
    : lit.text;
  return (
    raw.includes(".") ||
    raw.includes("e") ||
    raw.includes("E") ||
    !Number.isInteger(Number(lit.text))
  );
}

/**
 * Helper for `compilePatternSource()`, which reads a numeric literal value or
 * resolves a module-level constant numeric/bigint identifier.
 */
function readNumberValue(
  expr: ts.Expression | undefined,
  constScalars?: ReadonlyMap<string, ConstScalarValue>,
): number | undefined {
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
  if (ts.isIdentifier(unwrapped) && constScalars?.has(unwrapped.text)) {
    const val = constScalars.get(unwrapped.text);
    if (typeof val === "number") return val;
    if (typeof val === "bigint") return Number(val);
  }
  return undefined;
}

/**
 * Helper for `compilePatternSource()`, which formats a joined column name under
 * an explicit `rightPrefix`.
 */
function formatPrefixedName(prefix: string, columnName: string): string {
  if (prefix.length === 0) return columnName;
  if (
    prefix.endsWith("_") ||
    prefix.endsWith(".") ||
    prefix.endsWith(":")
  ) {
    return `${prefix}${columnName}`;
  }
  const head = columnName.charAt(0).toUpperCase();
  return `${prefix}${head}${columnName.slice(1)}`;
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
 * Helper checking whether `expr` is absent or explicitly `undefined`.
 */
function isOmittedPolicyExpr(expr: ts.Expression | undefined): boolean {
  if (expr === undefined) return true;
  const unwrapped = unwrapExpression(expr);
  return ts.isIdentifier(unwrapped) && unwrapped.text === "undefined";
}

/**
 * Helper reading a string or array of strings where every element must
 * statically resolve at compile time; returns `undefined` on any unresolved
 * element or non-literal expression.
 */
function readStrictStringArray(
  expr: ts.Expression | undefined,
  constStrings?: ReadonlyMap<string, string>,
): string[] | undefined {
  if (!expr) return undefined;
  const unwrapped = unwrapExpression(expr);
  const single = readStringOrConst(unwrapped, constStrings);
  if (single !== undefined) return [single];
  if (ts.isArrayLiteralExpression(unwrapped)) {
    const out: string[] = [];
    for (const el of unwrapped.elements) {
      const s = readStringOrConst(el, constStrings);
      if (s === undefined) return undefined;
      out.push(s);
    }
    return out;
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
    case "viewerDid":
    case "spaceDid":
    case "nowMs":
    case "nowNsec":
    case "nowIso":
    case "tzOffsetMin":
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
  #capColumnSsaTypes: Map<string, SsaValueType>;
  #onDiagnostic?: (
    code: CompileDiagnostic["code"],
    message: string,
    severity?: CompileDiagnostic["severity"],
  ) => void;
  #unsupportedReasons: string[] = [];
  #envNamespaceNames = new Set<string>();
  #synthesizeObjectReturn?: SynthesizeObjectTupleOptions;
  #tupleArgReg?: number;
  #inliningFunctions = new Set<string>();
  #loopStack: LoopControlFrame[] = [];
  #loopCount = 0;
  #pcDepth = 0;
  #pcCondStack: number[] = [];
  #exitTaintReg: number | undefined;
  #earlyReturnCount = 0;
  #mutatedVarFrames: {
    readonly scopeDepth: number;
    readonly regs: Set<number>;
  }[] = [];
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
    capColumnSsaTypes: Map<string, SsaValueType> = new Map(),
    onDiagnostic?: (
      code: CompileDiagnostic["code"],
      message: string,
      severity?: CompileDiagnostic["severity"],
    ) => void,
  ) {
    this.#relationsByName = relationsByName;
    this.#constScalars = constScalars;
    this.#constStrings = constStrings;
    this.#localFunctions = localFunctions;
    this.#capColumnSsaTypes = capColumnSsaTypes;
    this.#onDiagnostic = onDiagnostic;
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

  /** Reasons recorded when encountering constructs outside `TypedSSA`. */
  get unsupportedReasons(): readonly string[] {
    return this.#unsupportedReasons;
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
    this.#synthesizeObjectReturn = options.synthesizeObjectReturn;
    if (this.#coerceReturnToBool && this.#targetReturnType === undefined) {
      this.#targetReturnType = "bool";
    }

    const paramTypes: SsaValueType[] = [];
    if (options.manifestParams !== undefined) {
      for (const p of options.manifestParams) {
        paramTypes.push(p.kind);
      }
      this.#bindManifestParameters(fn.parameters, options.manifestParams);
    } else if (options.omitTupleArgForViewKernel) {
      if (options.viewEnvIdentName) {
        this.#envNamespaceNames.add(options.viewEnvIdentName);
      }
      const extraAliases = new Map<string, string>(
        options.viewEnvAliases ?? [],
      );
      if (fn.parameters.length > 1) {
        const secondParam = fn.parameters[1];
        if (ts.isIdentifier(secondParam.name)) {
          this.#envNamespaceNames.add(secondParam.name.text);
        } else if (ts.isObjectBindingPattern(secondParam.name)) {
          for (const el of secondParam.name.elements) {
            if (!ts.isIdentifier(el.name)) continue;
            const propName = el.propertyName &&
                (ts.isIdentifier(el.propertyName) ||
                  ts.isStringLiteral(el.propertyName))
              ? el.propertyName.text
              : el.name.text;
            extraAliases.set(el.name.text, propName);
          }
        }
      }
      for (let j = 0; j < (options.viewKernelParams?.length ?? 0); j++) {
        const desc = options.viewKernelParams![j];
        paramTypes.push(desc.kind);
        this.#bindSingleManifestParam(desc.name, j, desc);
        const bound = this.#lookup(desc.name);
        if (bound) {
          for (const [aliasName, targetProp] of extraAliases) {
            if (targetProp === desc.name && aliasName !== desc.name) {
              this.#defineVar(aliasName, bound);
            }
          }
        }
      }
    } else if (
      options.viewKernelParams !== undefined &&
      options.viewKernelParams.length > 0
    ) {
      paramTypes.push("tuple");
      const tupleReg = this.#allocReg();
      this.#tupleArgReg = tupleReg;
      this.#instructions.push({
        op: "load_arg",
        dst: tupleReg,
        argIndex: 0,
        expectedType: "tuple",
      });
      if (fn.parameters.length > 0) {
        this.#bindParameterPattern(
          fn.parameters[0].name,
          tupleReg,
          "tuple",
          options.defaultTupleSchema,
          0,
        );
      }
      if (options.viewEnvIdentName) {
        this.#envNamespaceNames.add(options.viewEnvIdentName);
      }
      const extraAliases = new Map<string, string>(
        options.viewEnvAliases ?? [],
      );
      if (fn.parameters.length > 1) {
        const secondParam = fn.parameters[1];
        if (ts.isIdentifier(secondParam.name)) {
          this.#envNamespaceNames.add(secondParam.name.text);
        } else if (ts.isObjectBindingPattern(secondParam.name)) {
          for (const el of secondParam.name.elements) {
            if (!ts.isIdentifier(el.name)) continue;
            const propName = el.propertyName &&
                (ts.isIdentifier(el.propertyName) ||
                  ts.isStringLiteral(el.propertyName))
              ? el.propertyName.text
              : el.name.text;
            extraAliases.set(el.name.text, propName);
          }
        }
      }
      for (let j = 0; j < options.viewKernelParams.length; j++) {
        const desc = options.viewKernelParams[j];
        paramTypes.push(desc.kind);
        this.#bindSingleManifestParam(desc.name, j + 1, desc);
        const bound = this.#lookup(desc.name);
        if (bound) {
          for (const [aliasName, targetProp] of extraAliases) {
            if (targetProp === desc.name && aliasName !== desc.name) {
              this.#defineVar(aliasName, bound);
            }
          }
        }
      }
    } else {
      for (let i = 0; i < fn.parameters.length; i++) {
        const param = fn.parameters[i];
        const paramType: SsaValueType = "tuple";
        paramTypes.push(paramType);
        const reg = this.#allocReg();
        if (i === 0) this.#tupleArgReg = reg;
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
    if (
      (fn.body && this.#bodyNeedsExitTaint(fn.body)) ||
      (options.trailingReturnExpr !== undefined &&
        this.#bodyNeedsExitTaint(options.trailingReturnExpr))
    ) {
      this.#exitTaintReg = this.#allocReg();
      this.#instructions.push({
        op: "const_bool",
        dst: this.#exitTaintReg,
        value: true,
      });
    }
    if (fn.body) {
      if (ts.isBlock(fn.body)) {
        retBinding = this.#emitBlock(fn.body, options.trailingReturnExpr);
      } else {
        const unwrappedBody = unwrapExpression(fn.body);
        if (
          this.#synthesizeObjectReturn &&
          ts.isObjectLiteralExpression(unwrappedBody)
        ) {
          retBinding = this.#emitSynthesizedObjectTuple(unwrappedBody);
        } else {
          retBinding = this.#emitExpr(fn.body);
        }
        if (options.trailingReturnExpr !== undefined) {
          retBinding = this.#emitExpr(options.trailingReturnExpr);
        }
      }
    } else if (options.trailingReturnExpr !== undefined) {
      retBinding = this.#emitExpr(options.trailingReturnExpr);
    }
    if (
      retBinding &&
      options.stripReturnedUtf8Prefix !== undefined &&
      options.stripReturnedUtf8Prefix.length > 0
    ) {
      const utf8Val = this.#coerceToUtf8(retBinding);
      const prefix = options.stripReturnedUtf8Prefix;
      const zeroReg = this.#allocReg();
      this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
      const prefReg = this.#allocReg();
      this.#instructions.push({
        op: "const_utf8",
        dst: prefReg,
        value: prefix,
      });
      const prefLenReg = this.#allocReg();
      this.#instructions.push({
        op: "const_i64",
        dst: prefLenReg,
        value: BigInt(prefix.length),
      });
      const headReg = this.#allocReg();
      this.#instructions.push({
        op: "str_slice_utf16",
        dst: headReg,
        src: utf8Val.reg,
        start: zeroReg,
        end: prefLenReg,
      });
      const condReg = this.#allocReg();
      this.#instructions.push({
        op: "eq",
        dst: condReg,
        lhs: headReg,
        rhs: prefReg,
      });
      const fullLenReg = this.#allocReg();
      this.#instructions.push({
        op: "str_len_utf16",
        dst: fullLenReg,
        src: utf8Val.reg,
      });
      const tailReg = this.#allocReg();
      this.#instructions.push({
        op: "str_slice_utf16",
        dst: tailReg,
        src: utf8Val.reg,
        start: prefLenReg,
        end: fullLenReg,
      });
      const outReg = this.#allocReg();
      this.#instructions.push({
        op: "select",
        dst: outReg,
        condReg,
        whenTrueReg: tailReg,
        whenFalseReg: utf8Val.reg,
      });
      retBinding = {
        reg: outReg,
        type: "utf8",
        isSecretOrTuple: utf8Val.isSecretOrTuple,
      };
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
      epilogueRet = this.#taintBindingWithCondRegs(epilogueRet, [
        ...this.#pcCondStack,
        ...(this.#exitTaintReg !== undefined ? [this.#exitTaintReg] : []),
      ]);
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
    | {
      readonly scope: Map<string, SsaBinding>;
      readonly scopeIndex: number;
      readonly binding: SsaBinding;
    }
    | undefined {
    for (let i = this.#scopes.length - 1; i >= 0; i--) {
      const scope = this.#scopes[i];
      const binding = scope.get(name);
      if (binding) return { scope, scopeIndex: i, binding };
    }
    return undefined;
  }

  #pushPc(condReg: number): void {
    this.#instructions.push({ op: "pc_push", condReg });
    this.#pcDepth += 1;
    this.#pcCondStack.push(condReg);
  }

  #popPc(emitInstruction = true): void {
    this.#pcDepth -= 1;
    this.#pcCondStack.pop();
    if (emitInstruction) {
      this.#instructions.push({ op: "pc_pop" });
    }
  }

  #recordMutatedVar(scopeIndex: number, reg: number): void {
    if (reg < 0) return;
    for (const frame of this.#mutatedVarFrames) {
      if (scopeIndex < frame.scopeDepth) {
        frame.regs.add(reg);
      }
    }
  }

  #taintExitWithCond(condReg: number): void {
    if (this.#exitTaintReg === undefined) return;
    this.#instructions.push({
      op: "select",
      dst: this.#exitTaintReg,
      condReg,
      whenTrueReg: this.#exitTaintReg,
      whenFalseReg: this.#exitTaintReg,
    });
  }

  #bodyNeedsExitTaint(body: ts.Node): boolean {
    let needed = false;
    const topBlockStmts = ts.isBlock(body) ? body.statements : undefined;
    const scan = (node: ts.Node): void => {
      if (needed) return;
      if (
        node !== body &&
        (ts.isArrowFunction(node) ||
          ts.isFunctionExpression(node) ||
          ts.isFunctionDeclaration(node))
      ) {
        return;
      }
      if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
        if (node.expression.text === "assert") {
          needed = true;
          return;
        }
        const localFn = this.#localFunctions.get(node.expression.text);
        if (localFn?.body && this.#bodyNeedsExitTaint(localFn.body)) {
          needed = true;
          return;
        }
      }
      if (ts.isReturnStatement(node)) {
        const isFinalTopReturn = topBlockStmts !== undefined &&
          topBlockStmts[topBlockStmts.length - 1] === node;
        if (!isFinalTopReturn) {
          needed = true;
          return;
        }
      }
      ts.forEachChild(node, scan);
    };
    scan(body);
    return needed;
  }

  #taintMutatedVars(condReg: number, regs: ReadonlySet<number>): void {
    for (const mutReg of regs) {
      this.#instructions.push({
        op: "select",
        dst: mutReg,
        condReg,
        whenTrueReg: mutReg,
        whenFalseReg: mutReg,
      });
    }
  }

  #taintBindingWithCondRegs(
    val: SsaBinding,
    condRegs: readonly number[],
  ): SsaBinding {
    if (condRegs.length === 0) return val;
    const seen = new Set<number>();
    let curReg = val.reg;
    for (const cReg of condRegs) {
      if (seen.has(cReg)) continue;
      seen.add(cReg);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "select",
        dst,
        condReg: cReg,
        whenTrueReg: curReg,
        whenFalseReg: curReg,
      });
      curReg = dst;
    }
    return { ...val, reg: curReg };
  }

  #reportUnsupported(reason: string, message: string): void {
    this.#unsupportedReasons.push(reason);
    this.#onDiagnostic?.("UNSUPPORTED_SYNTAX", message, "error");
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

    if (
      cbParams.length === 1 &&
      ts.isIdentifier(cbParams[0].name) &&
      (manifestParams.length > 1 ||
        cbParams[0].name.text !== manifestParams[0]?.name)
    ) {
      const nsIdent = cbParams[0].name.text;
      this.#envNamespaceNames.add(nsIdent);
      for (let i = 0; i < manifestParams.length; i++) {
        this.#bindSingleManifestParam(
          manifestParams[i].name,
          i,
          manifestParams[i],
        );
      }
      if (manifestParams.length === 1) {
        const firstBound = this.#lookup(manifestParams[0].name);
        if (firstBound !== undefined && nsIdent !== manifestParams[0].name) {
          this.#defineVar(nsIdent, firstBound);
        }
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
        const slot = this.#resolveSlot(
          schema,
          propName,
          i,
          argIndex !== undefined && nestedRel !== undefined,
        );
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
    suppressUntypedDiag = false,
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
      this.#reportUnsupported(
        `unknown-column:${schema.name}.${propName}`,
        `Unknown column \`${propName}\` on relation \`${schema.name}\`.`,
      );
      return {
        slotId: fallbackIdx,
        ssaType: "utf8",
        isSecret: false,
      };
    }
    if (!suppressUntypedDiag) {
      this.#onDiagnostic?.(
        "UNSUPPORTED_SYNTAX",
        `Untyped tuple property \`.${propName}\` lacks a declared schema.`,
        "cost-opt-in",
      );
    }
    let hash = 0;
    for (let i = 0; i < propName.length; i++) {
      hash = (hash * 31 + propName.charCodeAt(i)) & 0x7fff;
    }
    return {
      slotId: hash % 64,
      ssaType: "utf8",
      isSecret: false,
    };
  }

  #emitBlock(
    block: ts.Block,
    trailingReturnExpr?: ts.Expression,
  ): SsaBinding | undefined {
    this.#scopes.push(new Map());
    let lastReturn: SsaBinding | undefined;
    for (const stmt of block.statements) {
      const res = this.#emitStatement(stmt);
      if (res) lastReturn = res;
    }
    if (trailingReturnExpr !== undefined) {
      lastReturn = this.#emitExpr(trailingReturnExpr);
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
    if (targetType === "f64" && binding.type === "i64") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "i64_to_f64", dst, src: binding.reg });
      return {
        reg: dst,
        type: "f64",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
    if (targetType === "i64" && binding.type === "f64") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "f64_to_i64", dst, src: binding.reg });
      return {
        reg: dst,
        type: "i64",
        isSecretOrTuple: binding.isSecretOrTuple,
      };
    }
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
    if (binding.type === "f64") {
      const zeroReg = this.#allocReg();
      const eqReg = this.#allocReg();
      const dst = this.#allocReg();
      this.#instructions.push({ op: "const_f64", dst: zeroReg, value: 0 });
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
        const unwrappedInit = unwrapExpression(decl.initializer);
        if (
          ts.isIdentifier(unwrappedInit) &&
          this.#envNamespaceNames.has(unwrappedInit.text)
        ) {
          for (const el of decl.name.elements) {
            if (!ts.isIdentifier(el.name)) continue;
            const propName = el.propertyName &&
                (ts.isIdentifier(el.propertyName) ||
                  ts.isStringLiteral(el.propertyName))
              ? el.propertyName.text
              : el.name.text;
            const bound = this.#lookup(propName);
            if (bound) {
              this.#defineVar(el.name.text, bound);
            }
          }
        } else {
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

  #emitDepthBalancedJump(targetPc: number, popsBeforeJump: number): number {
    for (let i = 0; i < popsBeforeJump; i++) {
      this.#instructions.push({ op: "pc_pop" });
    }
    const falseReg = this.#allocReg();
    this.#instructions.push({ op: "const_bool", dst: falseReg, value: false });
    const jumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: falseReg,
      targetPc,
    });
    for (let i = 0; i < popsBeforeJump; i++) {
      this.#instructions.push({ op: "pc_push", condReg: falseReg });
    }
    return jumpIdx;
  }

  #hasBranchTargeting(pc: number): boolean {
    return this.#instructions.some(
      (inst) => inst.op === "branch_if_not" && inst.targetPc === pc,
    );
  }

  #isCurrentPcUnreachable(): boolean {
    if (this.#instructions.length === 0) return false;
    const last = this.#instructions[this.#instructions.length - 1];
    return (
      last.op === "ret" &&
      !this.#hasBranchTargeting(this.#instructions.length)
    );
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
      let val: SsaBinding;
      if (!stmt.expression) {
        val = this.#emitConstNull();
      } else {
        const unwrappedRet = unwrapExpression(stmt.expression);
        if (
          this.#synthesizeObjectReturn &&
          ts.isObjectLiteralExpression(unwrappedRet)
        ) {
          val = this.#emitSynthesizedObjectTuple(unwrappedRet);
        } else {
          val = this.#emitExpr(stmt.expression);
        }
      }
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
      val = this.#taintBindingWithCondRegs(val, [
        ...this.#pcCondStack,
        ...(this.#exitTaintReg !== undefined ? [this.#exitTaintReg] : []),
      ]);
      if (this.#pcCondStack.length > 0) {
        this.#earlyReturnCount += 1;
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
        const pops = Math.max(0, this.#pcDepth - top.pcDepthAtLoop);
        top.breakPatches.push(this.#emitDepthBalancedJump(0, pops));
      }
      return undefined;
    }

    if (ts.isContinueStatement(stmt)) {
      const top = this.#loopStack[this.#loopStack.length - 1];
      if (top) {
        const pops = Math.max(0, this.#pcDepth - top.pcDepthAtLoop);
        top.continuePatches.push(this.#emitDepthBalancedJump(0, pops));
      }
      return undefined;
    }

    if (ts.isBlock(stmt)) {
      return this.#emitBlock(stmt);
    }

    if (
      ts.isEmptyStatement(stmt) ||
      ts.isTypeAliasDeclaration(stmt) ||
      ts.isInterfaceDeclaration(stmt)
    ) {
      return undefined;
    }

    this.#reportUnsupported(
      `unsupported-statement:${ts.SyntaxKind[stmt.kind]}`,
      `Unsupported statement syntax (${ts.SyntaxKind[stmt.kind]}).`,
    );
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
    const outerScopeDepth = this.#scopes.length;
    const headerPc = this.#instructions.length;
    const cond = this.#coerceToBool(this.#emitExpr(stmt.expression));
    this.#pushPc(cond.reg);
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
    const prevEarlyReturns = this.#earlyReturnCount;
    const mutFrame = { scopeDepth: outerScopeDepth, regs: new Set<number>() };
    this.#mutatedVarFrames.push(mutFrame);
    this.#loopStack.push(frame);
    this.#scopes.push(new Map());
    this.#emitStatement(stmt.statement);
    this.#scopes.pop();
    this.#loopStack.pop();
    this.#mutatedVarFrames.pop();

    const continueTargetPc = this.#instructions.length;
    for (const cIdx of frame.continuePatches) {
      this.#patchJump(cIdx, continueTargetPc);
    }
    this.#emitDepthBalancedJump(headerPc, 1);

    const exitPopPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitPopPc);
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPopPc);
    }
    this.#popPc();
    this.#taintMutatedVars(cond.reg, mutFrame.regs);
    if (this.#earlyReturnCount > prevEarlyReturns) {
      this.#taintExitWithCond(cond.reg);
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

    const outerScopeDepth = this.#scopes.length;
    const headerPc = this.#instructions.length;
    let exitJumpIdx: number | undefined;
    let condReg: number | undefined;
    const hasCond = stmt.condition !== undefined;
    if (stmt.condition) {
      const cond = this.#coerceToBool(this.#emitExpr(stmt.condition));
      condReg = cond.reg;
      this.#pushPc(cond.reg);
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
    const prevEarlyReturns = this.#earlyReturnCount;
    const mutFrame = { scopeDepth: outerScopeDepth, regs: new Set<number>() };
    if (hasCond) {
      this.#mutatedVarFrames.push(mutFrame);
    }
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
    if (hasCond) {
      this.#mutatedVarFrames.pop();
      this.#emitDepthBalancedJump(headerPc, 1);
      const exitPopPc = this.#instructions.length;
      if (exitJumpIdx !== undefined) {
        this.#patchJump(exitJumpIdx, exitPopPc);
      }
      for (const bIdx of frame.breakPatches) {
        this.#patchJump(bIdx, exitPopPc);
      }
      this.#popPc();
      if (condReg !== undefined) {
        this.#taintMutatedVars(condReg, mutFrame.regs);
        if (this.#earlyReturnCount > prevEarlyReturns) {
          this.#taintExitWithCond(condReg);
        }
      }
    } else {
      this.#emitUnconditionalJump(headerPc);
      const exitPc = this.#instructions.length;
      for (const bIdx of frame.breakPatches) {
        this.#patchJump(bIdx, exitPc);
      }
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

    const outerScopeDepth = this.#scopes.length;
    const headerPc = this.#instructions.length;
    const condReg = this.#allocReg();
    this.#instructions.push({
      op: "lt_i64",
      dst: condReg,
      lhs: idxReg,
      rhs: countReg,
    });
    this.#pushPc(condReg);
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
    const prevEarlyReturns = this.#earlyReturnCount;
    const mutFrame = { scopeDepth: outerScopeDepth, regs: new Set<number>() };
    this.#mutatedVarFrames.push(mutFrame);
    this.#loopStack.push(frame);
    this.#emitStatement(stmt.statement);
    this.#loopStack.pop();
    this.#mutatedVarFrames.pop();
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
    this.#emitDepthBalancedJump(headerPc, 1);

    const exitPopPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitPopPc);
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, exitPopPc);
    }
    this.#popPc();
    this.#taintMutatedVars(condReg, mutFrame.regs);
    if (this.#earlyReturnCount > prevEarlyReturns) {
      this.#taintExitWithCond(condReg);
    }
  }

  #emitDoStatement(stmt: ts.DoStatement): void {
    this.#loopCount += 1;
    const loopCarryReg = this.#allocReg();
    this.#instructions.push({
      op: "const_bool",
      dst: loopCarryReg,
      value: true,
    });

    const bodyStartPc = this.#instructions.length;
    this.#pushPc(loopCarryReg);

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
    this.#emitCopyToReg(loopCarryReg, cond.reg, "bool");
    this.#instructions.push({ op: "pc_push", condReg: cond.reg });
    const exitJumpIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });
    this.#emitDepthBalancedJump(bodyStartPc, 2);

    const exitFromCondPc = this.#instructions.length;
    this.#patchJump(exitJumpIdx, exitFromCondPc);
    this.#instructions.push({ op: "pc_pop" });

    const breakPopPc = this.#instructions.length;
    for (const bIdx of frame.breakPatches) {
      this.#patchJump(bIdx, breakPopPc);
    }
    this.#popPc();
  }

  #emitIfStatement(stmt: ts.IfStatement): SsaBinding | undefined {
    const outerScopeDepth = this.#scopes.length;
    const rawCond = this.#emitExpr(stmt.expression);
    const cond = this.#coerceToBool(rawCond);
    this.#pushPc(cond.reg);

    const branchIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    const prevEarlyReturns = this.#earlyReturnCount;
    const mutFrame = { scopeDepth: outerScopeDepth, regs: new Set<number>() };
    this.#mutatedVarFrames.push(mutFrame);

    this.#scopes.push(new Map());
    this.#emitStatement(stmt.thenStatement);
    const thenUnreachable = this.#isCurrentPcUnreachable();
    this.#scopes.pop();

    let elseUnreachable = false;
    if (stmt.elseStatement) {
      let skipElseIdx: number | undefined;
      if (!thenUnreachable) {
        skipElseIdx = this.#emitUnconditionalJump(0);
      }

      const elseStartPc = this.#instructions.length;
      this.#patchJump(branchIdx, elseStartPc);

      this.#scopes.push(new Map());
      this.#emitStatement(stmt.elseStatement);
      elseUnreachable = this.#isCurrentPcUnreachable();
      this.#scopes.pop();

      if (skipElseIdx !== undefined) {
        this.#patchJump(skipElseIdx, this.#instructions.length);
      }
    } else {
      this.#patchJump(branchIdx, this.#instructions.length);
    }

    this.#mutatedVarFrames.pop();
    const joinReachable = !stmt.elseStatement ||
      !thenUnreachable ||
      !elseUnreachable;
    this.#popPc(joinReachable);
    if (joinReachable) {
      this.#taintMutatedVars(cond.reg, mutFrame.regs);
      if (this.#earlyReturnCount > prevEarlyReturns) {
        this.#taintExitWithCond(cond.reg);
      }
    }

    return undefined;
  }

  #emitConstNull(): SsaBinding {
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_null", dst });
    return { reg: dst, type: "null" };
  }

  #resolveEnvPropBinding(expr: ts.Expression): SsaBinding | undefined {
    if (
      ts.isPropertyAccessExpression(expr) &&
      ts.isIdentifier(expr.expression) &&
      this.#envNamespaceNames.has(expr.expression.text)
    ) {
      return this.#lookup(expr.name.text);
    }
    return undefined;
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
    const envBound = this.#resolveEnvPropBinding(target);
    if (envBound !== undefined || ts.isIdentifier(target)) {
      const bound = envBound ??
        this.#lookup((target as ts.Identifier).text);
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
    this.#pushPc(nullReg);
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
    this.#popPc();
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "select",
      dst,
      condReg: nullReg,
      whenTrueReg: resReg,
      whenFalseReg: resReg,
    });
    return {
      reg: dst,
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
    this.#pushPc(nullReg);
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
    this.#popPc();
    const dst = this.#allocReg();
    this.#instructions.push({
      op: "select",
      dst,
      condReg: nullReg,
      whenTrueReg: resReg,
      whenFalseReg: resReg,
    });
    return {
      reg: dst,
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
      if (!isFloatNumericLiteral(expr)) {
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
      this.#reportUnsupported(
        `unresolved-identifier:${expr.text}`,
        `Unresolved identifier \`${expr.text}\`.`,
      );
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

    this.#reportUnsupported(
      `unsupported-expr:${ts.SyntaxKind[expr.kind]}`,
      `Unsupported expression syntax (${ts.SyntaxKind[expr.kind]}).`,
    );
    return this.#emitConstNull();
  }

  #exprLooksFloat(rawExpr: ts.Expression): boolean {
    const expr = unwrapExpression(rawExpr);
    if (ts.isNumericLiteral(expr)) {
      return isFloatNumericLiteral(expr);
    }
    if (
      ts.isPrefixUnaryExpression(expr) &&
      expr.operator === ts.SyntaxKind.MinusToken
    ) {
      return this.#exprLooksFloat(expr.operand);
    }
    if (ts.isIdentifier(expr)) {
      const bound = this.#lookup(expr.text);
      if (bound) return bound.type === "f64";
      const c = this.#constScalars.get(expr.text);
      return typeof c === "number" && !Number.isInteger(c);
    }
    if (ts.isCallExpression(expr) && ts.isIdentifier(expr.expression)) {
      return expr.expression.text === "i64ToF64";
    }
    if (ts.isPropertyAccessExpression(expr)) {
      const envBound = this.#resolveEnvPropBinding(expr);
      if (envBound) return envBound.type === "f64";
      if (ts.isIdentifier(expr.expression)) {
        const objBound = this.#lookup(expr.expression.text);
        if (objBound?.type === "tuple" && objBound.relationSchema) {
          const col = objBound.relationSchema.columns.find((c) =>
            c.name === expr.name.text
          );
          return col?.kind === "f64";
        }
      }
      return false;
    }
    if (ts.isBinaryExpression(expr)) {
      const op = expr.operatorToken.kind;
      if (
        op === ts.SyntaxKind.PlusToken ||
        op === ts.SyntaxKind.MinusToken ||
        op === ts.SyntaxKind.AsteriskToken ||
        op === ts.SyntaxKind.SlashToken
      ) {
        const l = unwrapExpression(expr.left);
        const r = unwrapExpression(expr.right);
        if (ts.isStringLiteral(l) || ts.isStringLiteral(r)) return false;
        return this.#exprLooksFloat(l) || this.#exprLooksFloat(r);
      }
    }
    return false;
  }

  #ssaTypeToColumnKind(ty: SsaValueType): ColumnKind {
    switch (ty) {
      case "null":
        return "utf8";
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
      case "cap_compare":
      case "cap_read":
      case "cap_write":
      case "cap_stream":
        return "cap";
      case "utf8":
      case "tuple":
        return "utf8";
    }
  }

  #emitSynthesizedObjectTuple(
    objExpr: ts.ObjectLiteralExpression,
  ): SsaBinding {
    const synthOpts = this.#synthesizeObjectReturn!;
    const entries = new Map<
      string,
      {
        readonly binding: SsaBinding;
        readonly kind: ColumnKind;
        readonly nullable: boolean;
      }
    >();

    for (const prop of objExpr.properties) {
      if (ts.isSpreadAssignment(prop)) {
        const sp = this.#emitExpr(prop.expression);
        if (sp.type === "tuple" && sp.relationSchema) {
          for (const col of sp.relationSchema.columns) {
            if (col.nullable) continue;
            const capOverride = this.#capColumnSsaTypes.get(
              `${sp.relationSchema.relationId}:${col.slotId}`,
            );
            const expectedType = capOverride ?? columnKindToSsaType(col.kind);
            const dst = this.#allocReg();
            this.#instructions.push({
              op: "tuple_get",
              dst,
              tupleReg: sp.reg,
              slotId: col.slotId,
              expectedType,
            });
            entries.set(col.name, {
              binding: {
                reg: dst,
                type: expectedType,
                isSecretOrTuple: true,
              },
              kind: col.kind,
              nullable: false,
            });
          }
        }
      } else if (
        ts.isPropertyAssignment(prop) &&
        (ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name))
      ) {
        const propName = prop.name.text;
        const rawVal = this.#emitExpr(prop.initializer);
        const val = rawVal.type === "tuple"
          ? this.#emitDefaultOfType("utf8")
          : rawVal;
        entries.set(propName, {
          binding: val,
          kind: this.#ssaTypeToColumnKind(val.type),
          nullable: val.type === "null",
        });
      } else if (ts.isShorthandPropertyAssignment(prop)) {
        const propName = prop.name.text;
        const rawVal = this.#emitExpr(prop.name);
        const val = rawVal.type === "tuple"
          ? this.#emitDefaultOfType("utf8")
          : rawVal;
        entries.set(propName, {
          binding: val,
          kind: this.#ssaTypeToColumnKind(val.type),
          nullable: val.type === "null",
        });
      }
    }

    const inputSchema = synthOpts.defaultTupleSchema;
    const inputPkCol =
      inputSchema?.columns.find((c) =>
        inputSchema.primaryKeyFieldUids.includes(c.fieldUid)
      ) ?? inputSchema?.columns[0];

    const keyCandidate = entries.get("primaryKey") ??
      entries.get("id") ??
      entries.get("key") ??
      (inputPkCol ? entries.get(inputPkCol.name) : undefined);

    let keyBinding: SsaBinding;
    if (keyCandidate) {
      keyBinding = this.#coerceToUtf8(keyCandidate.binding);
    } else if (
      this.#tupleArgReg !== undefined &&
      inputPkCol !== undefined &&
      !inputPkCol.nullable
    ) {
      const capOverride = inputSchema
        ? this.#capColumnSsaTypes.get(
          `${inputSchema.relationId}:${inputPkCol.slotId}`,
        )
        : undefined;
      const expectedType = capOverride ?? columnKindToSsaType(inputPkCol.kind);
      const pkDst = this.#allocReg();
      this.#instructions.push({
        op: "tuple_get",
        dst: pkDst,
        tupleReg: this.#tupleArgReg,
        slotId: inputPkCol.slotId,
        expectedType,
      });
      keyBinding = this.#coerceToUtf8({
        reg: pkDst,
        type: expectedType,
        isSecretOrTuple: true,
      });
    } else {
      const firstEntry = entries.values().next().value;
      keyBinding = firstEntry
        ? this.#coerceToUtf8(firstEntry.binding)
        : this.#emitDefaultOfType("utf8");
    }

    const columns: ColumnDescriptor[] = [];
    const slotValues: { readonly slotId: SlotId; readonly reg: number }[] = [];
    for (const [colName, entry] of entries) {
      const slotId = columns.length;
      if (entry.binding.type.startsWith("cap_")) {
        this.#capColumnSsaTypes.set(
          `${synthOpts.relationId}:${slotId}`,
          entry.binding.type,
        );
      }
      columns.push({
        slotId,
        fieldUid: synthOpts.allocFieldUid(),
        name: colName,
        kind: entry.kind,
        nullable: entry.nullable,
      });
      slotValues.push({ slotId, reg: entry.binding.reg });
    }

    const pkCol =
      columns.find((c) =>
        c.name === "primaryKey" || c.name === "id" || c.name === "key"
      ) ??
        (inputPkCol
          ? columns.find((c) => c.name === inputPkCol.name)
          : undefined) ??
        columns[0];

    const synthSchema: RelationSchema = {
      relationId: synthOpts.relationId,
      descriptorId: 1,
      name: synthOpts.relationName,
      tableKind: "relation",
      primaryKeyFieldUids: pkCol ? [pkCol.fieldUid] : [],
      columns,
      skipPolicy: inputSchema?.skipPolicy ?? "forbidden",
      sharedPartitionMaxExistenceConfId:
        inputSchema?.sharedPartitionMaxExistenceConfId ?? 0,
      announcedAcrossSpaces: false,
      writeAuthorizedPrincipals: [],
    };

    const dst = this.#allocReg();
    this.#instructions.push({
      op: "make_tuple",
      dst,
      relationId: synthSchema.relationId,
      keyReg: keyBinding.reg,
      slotValues,
    });
    this.#outputRelationSchema = synthSchema;
    return {
      reg: dst,
      type: "tuple",
      relationSchema: synthSchema,
      isSecretOrTuple: true,
      keyBinding,
    };
  }

  #emitConditionalExpr(expr: ts.ConditionalExpression): SsaBinding {
    const cond = this.#coerceToBool(this.#emitExpr(expr.condition));
    const resReg = this.#allocReg();
    this.#pushPc(cond.reg);
    const branchToElseIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    let whenTrue = this.#emitExpr(expr.whenTrue);
    if (whenTrue.type === "i64" && this.#exprLooksFloat(expr.whenFalse)) {
      whenTrue = this.#coerceToType(whenTrue, "f64");
    }
    this.#emitCopyToReg(resReg, whenTrue.reg, whenTrue.type);
    const skipElseIdx = this.#emitUnconditionalJump(0);

    const elsePc = this.#instructions.length;
    this.#patchJump(branchToElseIdx, elsePc);

    let whenFalse = this.#emitExpr(expr.whenFalse);
    if (whenFalse.type !== whenTrue.type) {
      whenFalse = this.#coerceToType(whenFalse, whenTrue.type);
    }
    this.#emitCopyToReg(resReg, whenFalse.reg, whenTrue.type);

    this.#patchJump(skipElseIdx, this.#instructions.length);
    this.#popPc();

    const dst = this.#allocReg();
    this.#instructions.push({
      op: "select",
      dst,
      condReg: cond.reg,
      whenTrueReg: resReg,
      whenFalseReg: resReg,
    });
    return {
      reg: dst,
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
    const envBound = this.#resolveEnvPropBinding(expr);
    if (envBound !== undefined) {
      if (envBound.optionalArg !== undefined) {
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "load_arg",
          dst,
          argIndex: envBound.optionalArg.argIndex,
          expectedType: envBound.optionalArg.kind,
        });
        return { reg: dst, type: envBound.optionalArg.kind };
      }
      return envBound;
    }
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
      this.#reportUnsupported(
        `unsupported-property-access:${propName}`,
        `Unsupported property access \`.${propName}\` on \`${obj.type}\`.`,
      );
      return this.#emitDefaultOfType("utf8");
    }
    const slot = this.#resolveSlot(
      obj.relationSchema,
      propName,
      0,
      obj.argIndex !== undefined && directRel !== undefined,
    );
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
    const { scope, scopeIndex, binding } = entry;
    this.#recordMutatedVar(scopeIndex, binding.reg);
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
      if (ts.isNumericLiteral(target) && !isFloatNumericLiteral(target)) {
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
      const fOperand = this.#coerceToType(operand, "f64");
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
    const { scope, scopeIndex, binding } = existing;
    const coerced = this.#coerceToType(newVal, binding.type);
    this.#emitCopyToReg(binding.reg, coerced.reg, binding.type);
    this.#recordMutatedVar(scopeIndex, binding.reg);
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

  #promoteNumericPair(
    lhs: SsaBinding,
    rhs: SsaBinding,
  ): {
    readonly isFloat: boolean;
    readonly left: SsaBinding;
    readonly right: SsaBinding;
  } {
    if (lhs.type === "i64" && rhs.type === "i64") {
      return { isFloat: false, left: lhs, right: rhs };
    }
    if (lhs.type === "f64" || rhs.type === "f64") {
      return {
        isFloat: true,
        left: lhs.type === "f64" ? lhs : this.#coerceToType(lhs, "f64"),
        right: rhs.type === "f64" ? rhs : this.#coerceToType(rhs, "f64"),
      };
    }
    return {
      isFloat: false,
      left: lhs.type === "i64" ? lhs : this.#coerceToType(lhs, "i64"),
      right: rhs.type === "i64" ? rhs : this.#coerceToType(rhs, "i64"),
    };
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
      (op === ts.SyntaxKind.AmpersandAmpersandEqualsToken ||
        op === ts.SyntaxKind.BarBarEqualsToken) &&
      ts.isIdentifier(leftUnwrapped)
    ) {
      const cur = this.#emitExpr(leftUnwrapped);
      const cond = this.#coerceToBool(cur);
      const branchCondReg = op === ts.SyntaxKind.AmpersandAmpersandEqualsToken
        ? cond.reg
        : (() => {
          const inv = this.#allocReg();
          this.#instructions.push({ op: "not_bool", dst: inv, src: cond.reg });
          return inv;
        })();
      this.#pushPc(branchCondReg);
      const skipRhsIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: branchCondReg,
        targetPc: 0,
      });
      const rhs = this.#emitExpr(expr.right);
      const assigned = this.#assignToExistingVar(leftUnwrapped.text, rhs);
      this.#patchJump(skipRhsIdx, this.#instructions.length);
      this.#popPc();
      return {
        ...assigned,
        isSecretOrTuple: Boolean(
          cur.isSecretOrTuple || assigned.isSecretOrTuple,
        ),
      };
    }

    if (
      (op === ts.SyntaxKind.PlusEqualsToken ||
        op === ts.SyntaxKind.MinusEqualsToken ||
        op === ts.SyntaxKind.AsteriskEqualsToken ||
        op === ts.SyntaxKind.SlashEqualsToken ||
        op === ts.SyntaxKind.PercentEqualsToken) &&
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
      } else if (op === ts.SyntaxKind.PercentEqualsToken) {
        const opLeft = this.#coerceToType(cur, "i64");
        const opRight = this.#coerceToType(rhs, "i64");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "rem_i64",
          dst,
          lhs: opLeft.reg,
          rhs: opRight.reg,
        });
        computed = { reg: dst, type: "i64", isSecretOrTuple: secret };
      } else {
        const isInt = cur.type === "i64";
        const opRight = isInt
          ? this.#coerceToType(rhs, "i64")
          : this.#coerceToType(rhs, "f64");
        const opLeft = isInt ? cur : this.#coerceToType(cur, "f64");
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
      const envOpt = this.#resolveEnvPropBinding(leftUnwrapped);
      if (envOpt?.optionalArg !== undefined) {
        return this.#emitSafeOptionalArgCoalesce(
          envOpt.optionalArg.argIndex,
          envOpt.optionalArg.kind,
          expr.right,
        );
      }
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
      this.#pushPc(lBool.reg);
      const skipRhsIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: lBool.reg,
        targetPc: 0,
      });

      const rBool = this.#coerceToBool(this.#emitExpr(expr.right));
      this.#emitCopyToReg(resReg, rBool.reg, "bool");
      this.#patchJump(skipRhsIdx, this.#instructions.length);
      this.#popPc();

      const dst = this.#allocReg();
      this.#instructions.push({
        op: "select",
        dst,
        condReg: lBool.reg,
        whenTrueReg: resReg,
        whenFalseReg: resReg,
      });
      return {
        reg: dst,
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
        this.#pushPc(notLReg);
        const skipRhsIdx = this.#instructions.length;
        this.#instructions.push({
          op: "branch_if_not",
          condReg: notLReg,
          targetPc: 0,
        });

        const rBool = this.#coerceToBool(this.#emitExpr(expr.right));
        this.#emitCopyToReg(resReg, rBool.reg, "bool");
        this.#patchJump(skipRhsIdx, this.#instructions.length);
        this.#popPc();

        const dst = this.#allocReg();
        this.#instructions.push({
          op: "select",
          dst,
          condReg: lhs.reg,
          whenTrueReg: resReg,
          whenFalseReg: resReg,
        });
        return {
          reg: dst,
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
      this.#pushPc(notCondReg);
      const skipRhsIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: notCondReg,
        targetPc: 0,
      });

      const rhs = this.#coerceToType(this.#emitExpr(expr.right), lhs.type);
      this.#emitCopyToReg(resReg, rhs.reg, lhs.type);
      this.#patchJump(skipRhsIdx, this.#instructions.length);
      this.#popPc();

      const dst = this.#allocReg();
      this.#instructions.push({
        op: "select",
        dst,
        condReg: cond.reg,
        whenTrueReg: resReg,
        whenFalseReg: resReg,
      });
      return {
        reg: dst,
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
      const { isFloat, left, right } = this.#promoteNumericPair(lhs, rhs);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: isFloat ? "add_f64" : "add_i64",
        dst,
        lhs: left.reg,
        rhs: right.reg,
      });
      return {
        reg: dst,
        type: isFloat ? "f64" : "i64",
        isSecretOrTuple: secret,
      };
    }

    if (op === ts.SyntaxKind.PercentToken) {
      const lInt = this.#coerceToType(lhs, "i64");
      const rInt = this.#coerceToType(rhs, "i64");
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "rem_i64",
        dst,
        lhs: lInt.reg,
        rhs: rInt.reg,
      });
      return { reg: dst, type: "i64", isSecretOrTuple: secret };
    }

    if (
      op === ts.SyntaxKind.MinusToken ||
      op === ts.SyntaxKind.AsteriskToken ||
      op === ts.SyntaxKind.SlashToken
    ) {
      const { isFloat, left, right } = this.#promoteNumericPair(lhs, rhs);
      const opCode = op === ts.SyntaxKind.MinusToken
        ? (isFloat ? "sub_f64" : "sub_i64")
        : op === ts.SyntaxKind.AsteriskToken
        ? (isFloat ? "mul_f64" : "mul_i64")
        : (isFloat ? "div_f64" : "div_i64");
      const dst = this.#allocReg();
      this.#instructions.push({
        op: opCode,
        dst,
        lhs: left.reg,
        rhs: right.reg,
      });
      return {
        reg: dst,
        type: isFloat ? "f64" : "i64",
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
        (lhs.type === "f64" && rhs.type === "i64") ||
        (lhs.type === "i64" && rhs.type === "f64")
      ) {
        const lFloat = this.#coerceToType(lhs, "f64");
        const rFloat = this.#coerceToType(rhs, "f64");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "eq",
          dst,
          lhs: lFloat.reg,
          rhs: rFloat.reg,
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
      const { isFloat, left, right } = this.#promoteNumericPair(lhs, rhs);
      const dst = this.#allocReg();
      const useLe = op === ts.SyntaxKind.LessThanEqualsToken ||
        op === ts.SyntaxKind.GreaterThanEqualsToken;
      const flip = op === ts.SyntaxKind.GreaterThanToken ||
        op === ts.SyntaxKind.GreaterThanEqualsToken;
      this.#instructions.push({
        op: isFloat
          ? (useLe ? "le_f64" : "lt_f64")
          : (useLe ? "le_i64" : "lt_i64"),
        dst,
        lhs: flip ? right.reg : left.reg,
        rhs: flip ? left.reg : right.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }

    this.#reportUnsupported(
      `unsupported-binary-op:${ts.SyntaxKind[op]}`,
      `Unsupported binary operator (${ts.SyntaxKind[op]}).`,
    );
    return lhs;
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
        this.#taintExitWithCond(cond.reg);
        return this.#emitConstNull();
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
      if (fnName === "callerHasClearance" && expr.arguments.length >= 1) {
        const confId = Math.max(
          0,
          Math.trunc(
            readNumberValue(expr.arguments[0], this.#constScalars) ?? 0,
          ),
        );
        const dst = this.#allocReg();
        this.#instructions.push({ op: "caller_has_clearance", dst, confId });
        return { reg: dst, type: "bool" };
      }
      if (fnName === "i64ToF64" && expr.arguments.length >= 1) {
        const arg = this.#emitExpr(expr.arguments[0]);
        return arg.type === "f64" ? arg : this.#coerceToType(arg, "f64");
      }
      if (fnName === "f64ToI64" && expr.arguments.length >= 1) {
        const arg = this.#emitExpr(expr.arguments[0]);
        return arg.type === "i64" ? arg : this.#coerceToType(arg, "i64");
      }
      if (fnName === "regexMatch" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const pattern = this.#readRegexPatternArg(expr.arguments[1], ".*");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_match",
          dst,
          src: src.reg,
          pattern,
        });
        return { reg: dst, type: "bool", isSecretOrTuple: src.isSecretOrTuple };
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
      if (fnName === "strGraphemeCount" && expr.arguments.length >= 1) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_grapheme_count",
          dst,
          src: src.reg,
        });
        return { reg: dst, type: "i64", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "strGraphemeAt" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const idx = this.#coerceToType(
          this.#emitExpr(expr.arguments[1]),
          "i64",
        );
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_grapheme_at",
          dst,
          src: src.reg,
          indexReg: idx.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: Boolean(src.isSecretOrTuple || idx.isSecretOrTuple),
        };
      }
      if (fnName === "strCodepointSlice" && expr.arguments.length >= 3) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const start = this.#coerceToType(
          this.#emitExpr(expr.arguments[1]),
          "i64",
        );
        const end = this.#coerceToType(
          this.#emitExpr(expr.arguments[2]),
          "i64",
        );
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_codepoint_slice",
          dst,
          src: src.reg,
          startReg: start.reg,
          endReg: end.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: Boolean(
            src.isSecretOrTuple ||
              start.isSecretOrTuple ||
              end.isSecretOrTuple,
          ),
        };
      }
      if (fnName === "strIndexOf" && expr.arguments.length >= 2) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const needle = this.#coerceToUtf8(this.#emitExpr(expr.arguments[1]));
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_index_of",
          dst,
          src: src.reg,
          needleReg: needle.reg,
        });
        return {
          reg: dst,
          type: "i64",
          isSecretOrTuple: Boolean(
            src.isSecretOrTuple || needle.isSecretOrTuple,
          ),
        };
      }
      if (fnName === "strReplaceAll" && expr.arguments.length >= 3) {
        const src = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const from = this.#coerceToUtf8(this.#emitExpr(expr.arguments[1]));
        const to = this.#coerceToUtf8(this.#emitExpr(expr.arguments[2]));
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_replace_all",
          dst,
          src: src.reg,
          fromReg: from.reg,
          toReg: to.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: Boolean(
            src.isSecretOrTuple || from.isSecretOrTuple || to.isSecretOrTuple,
          ),
        };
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
        const targetMaxConfId =
          readNumberValue(expr.arguments[4], this.#constScalars) ?? 0;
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
      this.#reportUnsupported(
        `unsupported-call:${fnName}`,
        `Unsupported or non-inlinable call \`${fnName}()\`.`,
      );
      return this.#emitConstNull();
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
        method === "indexOf" &&
        recv.type === "utf8" &&
        expr.arguments[0]
      ) {
        const needle = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_index_of",
          dst,
          src: recv.reg,
          needleReg: needle.reg,
        });
        return {
          reg: dst,
          type: "i64",
          isSecretOrTuple: Boolean(
            recv.isSecretOrTuple || needle.isSecretOrTuple,
          ),
        };
      }
      if (
        method === "includes" &&
        recv.type === "utf8" &&
        expr.arguments[0]
      ) {
        const needle = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const idxReg = this.#allocReg();
        this.#instructions.push({
          op: "str_index_of",
          dst: idxReg,
          src: recv.reg,
          needleReg: needle.reg,
        });
        const zeroReg = this.#allocReg();
        this.#instructions.push({ op: "const_i64", dst: zeroReg, value: 0n });
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "le_i64",
          dst,
          lhs: zeroReg,
          rhs: idxReg,
        });
        return {
          reg: dst,
          type: "bool",
          isSecretOrTuple: Boolean(
            recv.isSecretOrTuple || needle.isSecretOrTuple,
          ),
        };
      }
      if (
        method === "replaceAll" &&
        recv.type === "utf8" &&
        expr.arguments.length >= 2
      ) {
        const from = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const to = this.#coerceToUtf8(this.#emitExpr(expr.arguments[1]));
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_replace_all",
          dst,
          src: recv.reg,
          fromReg: from.reg,
          toReg: to.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: Boolean(
            recv.isSecretOrTuple || from.isSecretOrTuple || to.isSecretOrTuple,
          ),
        };
      }
      if (method === "test" && expr.arguments[0]) {
        const strSrc = this.#coerceToUtf8(this.#emitExpr(expr.arguments[0]));
        const pat = this.#readRegexPatternArg(
          expr.expression.expression,
          ".*",
        );
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_match",
          dst,
          src: strSrc.reg,
          pattern: pat,
        });
        return {
          reg: dst,
          type: "bool",
          isSecretOrTuple: strSrc.isSecretOrTuple,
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
        const pat = this.#readRegexPatternArg(patExpr, ".*");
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
        method === "keys" ||
        method === "authorOf" ||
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

      this.#reportUnsupported(
        `unsupported-member-call:${method}`,
        `Unsupported member call \`.${method}()\`.`,
      );
      return this.#emitConstNull();
    }

    this.#reportUnsupported(
      "unsupported-call-expr",
      "Unsupported dynamic call expression.",
    );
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
    const start = this.#coerceToType(startRaw, "i64");
    let endReg: number;
    let endSecret = false;
    if (endArg) {
      const endRaw = this.#emitExpr(endArg);
      const end = this.#coerceToType(endRaw, "i64");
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

    if (method === "keys") {
      this.#readRelations.add(rel.relationId);
      const rawPrefix = args[0]
        ? this.#emitExpr(args[0])
        : this.#emitDefaultOfType("utf8");
      const prefix = this.#coerceToUtf8(rawPrefix);
      const rawLimit = args[1]
        ? readNumberValue(args[1], this.#constScalars)
        : undefined;
      const limit = Math.min(
        10_000,
        Math.max(0, Math.trunc(rawLimit ?? 2000)),
      );
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "relation_keys",
        dst,
        relationId: rel.relationId,
        prefixReg: prefix.reg,
        limit,
      });
      return {
        reg: dst,
        type: "utf8",
        isSecretOrTuple: Boolean(prefix.isSecretOrTuple) ||
          rel.sharedPartitionMaxExistenceConfId > 0,
      };
    }

    if (method === "authorOf") {
      this.#readRelations.add(rel.relationId);
      const rawKey = args[0]
        ? this.#emitExpr(args[0])
        : (boundKey ?? this.#emitDefaultOfType("utf8"));
      const key = this.#coerceToUtf8(rawKey);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "tuple_author_did",
        dst,
        relationId: rel.relationId,
        keyReg: key.reg,
      });
      return {
        reg: dst,
        type: "utf8",
        isSecretOrTuple: Boolean(key.isSecretOrTuple) ||
          rel.sharedPartitionMaxExistenceConfId > 0,
      };
    }

    if (rel.foreignSource !== undefined) {
      this.#onDiagnostic?.(
        "REACTIVE_WRITE_FORBIDDEN",
        `Cannot mutate read-only wish relation \`${rel.name}\` imported from \`${rel.foreignSource.spaceAlias}.${rel.foreignSource.viewName}\`.`,
      );
      return this.#emitConstNull();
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
          const randReg = this.#allocReg();
          this.#instructions.push({
            op: "seeded_rand_u64",
            dst: randReg,
            domainTag: `push:${rel.name}`,
          });
          seqKeyReg = randReg;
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
        ? readNumberValue(args[2], this.#constScalars)
        : undefined;
      const targetMaxConfId = explicitTargetConf ??
        rel.declaredConfId ??
        0;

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
      const explicitTargetConf = args[1]
        ? readNumberValue(args[1], this.#constScalars)
        : undefined;
      this.#instructions.push({
        op: "delete_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        targetMaxConfId: explicitTargetConf ??
          rel.sharedPartitionMaxExistenceConfId,
      });
      return this.#emitConstNull();
    }

    this.#reportUnsupported(
      `unsupported-relation-method:${method}`,
      `Unsupported relation method \`${rel.name}.${method}()\`.`,
    );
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
 * Helper for `compilePatternSource()`, which normalizes JSX text whitespace
 * following standard TSX/JSX multiline trimming rules.
 */
function normalizeJsxText(raw: string): string {
  if (!raw.includes("\n") && !raw.includes("\r")) {
    return raw;
  }
  const lines = raw.split(/\r\n|\n|\r/);
  const cleaned: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    let line = lines[i];
    if (i > 0) line = line.replace(/^[ \t]+/, "");
    if (i < lines.length - 1) line = line.replace(/[ \t]+$/, "");
    if (line.length > 0) cleaned.push(line);
  }
  return cleaned.join(" ");
}

/**
 * Helper for `JsxSurfaceLowerer`, which converts a `ConstScalarValue` into a
 * JSON-compatible literal value for `UiValueExpr`.
 */
function constScalarToUiLiteral(
  val: ConstScalarValue,
): string | number | boolean | null {
  if (typeof val === "bigint") {
    const asNum = Number(val);
    return Number.isSafeInteger(asNum) ? asNum : String(val);
  }
  return val;
}

/**
 * Helper for `compilePatternSource()`, which lowers a JSX element or fragment
 * into template HTML, `data-cf-slot` bindings, `userInputSlots`,
 * `firstScreenCompanionEdges`, and a declarative `UiNode` tree (`uiTree` +
 * `initialUiState`).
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
  #initialUiState: Record<string, string> = {};
  #trustedSurfaceStack: string[] = [];
  #sourceFile: ts.SourceFile;
  #bindingOperators: ReadonlyMap<string, OperatorMeta>;
  #relationsByName: ReadonlyMap<string, RelationSchema>;
  #relationsById: ReadonlyMap<RelationId, RelationSchema>;
  #constStrings: ReadonlyMap<string, string>;
  #constScalars: ReadonlyMap<string, ConstScalarValue>;
  #viewManifestBySymbol: ReadonlyMap<string, ViewManifest>;
  #handlerManifestBySymbol: ReadonlyMap<string, HandlerManifest>;

  /** Constructs an instance for lowering one UI surface subtree. */
  constructor(
    sourceFile: ts.SourceFile,
    bindingOperators: ReadonlyMap<string, OperatorMeta>,
    relationsByName: ReadonlyMap<string, RelationSchema>,
    relationsById: ReadonlyMap<RelationId, RelationSchema> = new Map(),
    constStrings: ReadonlyMap<string, string> = new Map(),
    constScalars: ReadonlyMap<string, ConstScalarValue> = new Map(),
    viewManifestBySymbol: ReadonlyMap<string, ViewManifest> = new Map(),
    handlerManifestBySymbol: ReadonlyMap<string, HandlerManifest> = new Map(),
  ) {
    this.#sourceFile = sourceFile;
    this.#bindingOperators = bindingOperators;
    this.#relationsByName = relationsByName;
    this.#relationsById = relationsById;
    this.#constStrings = constStrings;
    this.#constScalars = constScalars;
    this.#viewManifestBySymbol = viewManifestBySymbol;
    this.#handlerManifestBySymbol = handlerManifestBySymbol;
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
    includeUiTree = true,
  ): {
    readonly manifest: UiSurfaceManifest;
    readonly referencedOperators: readonly {
      readonly operatorId: string;
      readonly line: number;
    }[];
  } {
    const htmlTemplate = this.#renderNode(root);
    let uiTree: UiNode | undefined;
    if (includeUiTree) {
      if (trusted) this.#trustedSurfaceStack.push(surfaceId);
      const loweredNodes = this.#lowerUiChildNodes(root, new Set());
      if (trusted) this.#trustedSurfaceStack.pop();
      uiTree = loweredNodes.length === 1
        ? loweredNodes[0]
        : { kind: "element", tag: "div", children: loweredNodes };
    }
    const sourceOperatorId = explicitSourceOpId ||
      (this.#referencedOperators[0]?.operatorId ?? "root");
    const hasInitialUiState = Object.keys(this.#initialUiState).length > 0;

    return {
      manifest: {
        surfaceId,
        trusted,
        sourceOperatorId,
        htmlTemplate,
        slotBindings: this.#slotBindings,
        userInputSlots: this.#userInputSlots,
        firstScreenCompanionEdges: this.#companionEdges,
        ...(uiTree !== undefined ? { uiTree } : {}),
        ...(includeUiTree && hasInitialUiState
          ? { initialUiState: { ...this.#initialUiState } }
          : {}),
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

    if (tagName === "cf-each") {
      for (const attr of attributes.properties) {
        if (!ts.isJsxAttribute(attr) || !attr.initializer) continue;
        const name = attr.name.getText(this.#sourceFile);
        if (
          name === "view" &&
          ts.isJsxExpression(attr.initializer) &&
          attr.initializer.expression
        ) {
          this.#recordOperatorRef(attr.initializer.expression);
        }
      }
      const parts: string[] = [];
      for (const child of children) {
        if (ts.isJsxExpression(child) && child.expression) {
          const unwrapped = unwrapExpression(child.expression);
          if (
            (ts.isArrowFunction(unwrapped) ||
              ts.isFunctionExpression(unwrapped)) &&
            unwrapped.body
          ) {
            const jsxBody = this.#findFirstJsx(unwrapped.body);
            if (jsxBody) parts.push(this.#renderNode(jsxBody));
            continue;
          }
        }
        parts.push(this.#renderNode(child));
      }
      return `<!--@for-->${parts.join("")}<!--/@for-->`;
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

  #resolveViewName(expr: ts.Expression | undefined): string {
    if (!expr) return "default";
    const unwrapped = unwrapExpression(expr);
    const str = readStringOrConst(unwrapped, this.#constStrings);
    if (str !== undefined) {
      return this.#viewManifestBySymbol.get(str)?.name ?? str;
    }
    if (ts.isIdentifier(unwrapped)) {
      return this.#viewManifestBySymbol.get(unwrapped.text)?.name ??
        unwrapped.text;
    }
    if (
      ts.isCallExpression(unwrapped) &&
      ts.isPropertyAccessExpression(unwrapped.expression) &&
      unwrapped.expression.name.text === "get"
    ) {
      return this.#resolveViewName(unwrapped.expression.expression);
    }
    return unwrapped.getText(this.#sourceFile);
  }

  #inferViewPrimaryKeyField(
    viewSymbolExpr: ts.Expression | undefined,
    viewName: string,
  ): string {
    const symbolText = viewSymbolExpr &&
        ts.isIdentifier(unwrapExpression(viewSymbolExpr))
      ? (unwrapExpression(viewSymbolExpr) as ts.Identifier).text
      : viewName;
    const opMeta = this.#bindingOperators.get(symbolText) ??
      this.#bindingOperators.get(viewName);
    const relSchema = opMeta?.relationSchema;
    if (relSchema && relSchema.primaryKeyFieldUids.length > 0) {
      const pkCol = relSchema.columns.find((c) =>
        c.fieldUid === relSchema.primaryKeyFieldUids[0]
      );
      if (pkCol) return pkCol.name;
    }
    const viewManifest = this.#viewManifestBySymbol.get(symbolText) ??
      this.#viewManifestBySymbol.get(viewName);
    if (viewManifest) {
      if (viewManifest.keyLookupSlot !== undefined) {
        const keyCol = viewManifest.outputColumns.find((c) =>
          c.slotId === viewManifest.keyLookupSlot
        );
        if (keyCol) return keyCol.name;
      }
      const baseRel = this.#relationsById.get(viewManifest.baseRelationId);
      if (baseRel && baseRel.primaryKeyFieldUids.length > 0) {
        const basePk = baseRel.columns.find((c) =>
          c.fieldUid === baseRel.primaryKeyFieldUids[0]
        );
        if (
          basePk &&
          viewManifest.outputColumns.some((c) => c.name === basePk.name)
        ) {
          return basePk.name;
        }
      }
      const idCol = viewManifest.outputColumns.find((c) => c.name === "id") ??
        viewManifest.outputColumns[0];
      if (idCol) return idCol.name;
    }
    return "id";
  }

  #readJsxAttrString(attr: ts.JsxAttribute): string | undefined {
    if (!attr.initializer) return undefined;
    if (ts.isStringLiteral(attr.initializer)) return attr.initializer.text;
    if (
      ts.isJsxExpression(attr.initializer) &&
      attr.initializer.expression
    ) {
      return readStringOrConst(attr.initializer.expression, this.#constStrings);
    }
    return undefined;
  }

  #findJsxAttr(
    attributes: ts.JsxAttributes,
    targetName: string,
  ): ts.JsxAttribute | undefined {
    for (const prop of attributes.properties) {
      if (
        ts.isJsxAttribute(prop) &&
        prop.name.getText(this.#sourceFile) === targetName
      ) {
        return prop;
      }
    }
    return undefined;
  }

  #isJsxLikeBranch(expr: ts.Expression): boolean {
    const unwrapped = unwrapExpression(expr);
    if (
      ts.isJsxElement(unwrapped) ||
      ts.isJsxSelfClosingElement(unwrapped) ||
      ts.isJsxFragment(unwrapped)
    ) {
      return true;
    }
    if (ts.isConditionalExpression(unwrapped)) {
      return this.#isJsxLikeBranch(unwrapped.whenTrue) ||
        this.#isJsxLikeBranch(unwrapped.whenFalse);
    }
    if (
      ts.isBinaryExpression(unwrapped) &&
      unwrapped.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken
    ) {
      return this.#isJsxLikeBranch(unwrapped.right);
    }
    if (
      ts.isCallExpression(unwrapped) &&
      ts.isPropertyAccessExpression(unwrapped.expression) &&
      unwrapped.expression.name.text === "map"
    ) {
      const cb = unwrapped.arguments[0];
      if (
        cb &&
        (ts.isArrowFunction(cb) || ts.isFunctionExpression(cb)) &&
        cb.body
      ) {
        return this.#findFirstJsx(cb.body) !== undefined;
      }
    }
    return false;
  }

  #isEmptyUiBranchExpr(expr: ts.Expression): boolean {
    const unwrapped = unwrapExpression(expr);
    return (
      unwrapped.kind === ts.SyntaxKind.NullKeyword ||
      unwrapped.kind === ts.SyntaxKind.FalseKeyword ||
      (ts.isIdentifier(unwrapped) && unwrapped.text === "undefined") ||
      (ts.isStringLiteral(unwrapped) && unwrapped.text.length === 0)
    );
  }

  #lowerUiBranchNodes(
    expr: ts.Expression,
    activeItemVars: ReadonlySet<string>,
  ): UiNode[] {
    const unwrapped = unwrapExpression(expr);
    if (this.#isEmptyUiBranchExpr(unwrapped)) {
      return [];
    }
    if (
      ts.isJsxElement(unwrapped) ||
      ts.isJsxSelfClosingElement(unwrapped) ||
      ts.isJsxFragment(unwrapped)
    ) {
      return this.#lowerUiChildNodes(unwrapped, activeItemVars);
    }
    return this.#lowerUiExprNodes(unwrapped, activeItemVars);
  }

  #lowerUiCallbackBodyNodes(
    body: ts.ConciseBody,
    activeItemVars: ReadonlySet<string>,
  ): UiNode[] {
    if (!ts.isBlock(body)) {
      return this.#lowerUiBranchNodes(body, activeItemVars);
    }
    for (const stmt of body.statements) {
      if (ts.isReturnStatement(stmt) && stmt.expression) {
        return this.#lowerUiBranchNodes(stmt.expression, activeItemVars);
      }
    }
    return [];
  }

  #lowerUiChildNodes(
    node: ts.JsxChild,
    activeItemVars: ReadonlySet<string>,
  ): UiNode[] {
    if (ts.isJsxText(node)) {
      const text = normalizeJsxText(node.getText(this.#sourceFile));
      if (text.length === 0) return [];
      return [{ kind: "text", value: { kind: "literal", value: text } }];
    }
    if (ts.isJsxFragment(node)) {
      const out: UiNode[] = [];
      for (const child of node.children) {
        for (const item of this.#lowerUiChildNodes(child, activeItemVars)) {
          out.push(item);
        }
      }
      return out;
    }
    if (ts.isJsxSelfClosingElement(node)) {
      return this.#lowerUiElement(
        node.tagName.getText(this.#sourceFile),
        node.attributes,
        [],
        activeItemVars,
      );
    }
    if (ts.isJsxElement(node)) {
      return this.#lowerUiElement(
        node.openingElement.tagName.getText(this.#sourceFile),
        node.openingElement.attributes,
        Array.from(node.children),
        activeItemVars,
      );
    }
    if (ts.isJsxExpression(node)) {
      if (!node.expression) return [];
      return this.#lowerUiExprNodes(node.expression, activeItemVars);
    }
    return [];
  }

  #lowerUiExprNodes(
    rawExpr: ts.Expression,
    activeItemVars: ReadonlySet<string>,
  ): UiNode[] {
    const expr = unwrapExpression(rawExpr);
    if (this.#isEmptyUiBranchExpr(expr)) {
      return [];
    }

    if (
      ts.isJsxElement(expr) ||
      ts.isJsxSelfClosingElement(expr) ||
      ts.isJsxFragment(expr)
    ) {
      return this.#lowerUiChildNodes(expr, activeItemVars);
    }

    if (
      ts.isCallExpression(expr) &&
      ts.isPropertyAccessExpression(expr.expression) &&
      expr.expression.name.text === "map"
    ) {
      const cb = expr.arguments[0]
        ? unwrapExpression(expr.arguments[0])
        : undefined;
      if (
        cb &&
        (ts.isArrowFunction(cb) || ts.isFunctionExpression(cb)) &&
        cb.body
      ) {
        const viewExpr = expr.expression.expression;
        this.#recordOperatorRef(viewExpr);
        const viewName = this.#resolveViewName(viewExpr);
        const firstParam = cb.parameters[0];
        const itemVar = firstParam && ts.isIdentifier(firstParam.name)
          ? firstParam.name.text
          : "item";
        const nextItemVars = new Set(activeItemVars);
        nextItemVars.add(itemVar);

        let explicitKeyField: string | undefined;
        const firstJsx = this.#findFirstJsx(cb.body);
        if (
          firstJsx &&
          (ts.isJsxElement(firstJsx) || ts.isJsxSelfClosingElement(firstJsx))
        ) {
          const jsxAttrs = ts.isJsxElement(firstJsx)
            ? firstJsx.openingElement.attributes
            : firstJsx.attributes;
          const keyAttr = this.#findJsxAttr(jsxAttrs, "key");
          if (keyAttr) {
            const directKey = this.#readJsxAttrString(keyAttr);
            if (directKey) {
              explicitKeyField = directKey;
            } else if (
              keyAttr.initializer &&
              ts.isJsxExpression(keyAttr.initializer) &&
              keyAttr.initializer.expression
            ) {
              const keyExpr = unwrapExpression(keyAttr.initializer.expression);
              if (
                ts.isPropertyAccessExpression(keyExpr) &&
                ts.isIdentifier(keyExpr.expression) &&
                keyExpr.expression.text === itemVar
              ) {
                explicitKeyField = keyExpr.name.text;
              }
            }
          }
        }
        const keyField = explicitKeyField ??
          this.#inferViewPrimaryKeyField(viewExpr, viewName);
        const children = this.#lowerUiCallbackBodyNodes(cb.body, nextItemVars);
        return [{
          kind: "repeat",
          viewName,
          itemVar,
          keyField,
          children,
        }];
      }
    }

    if (
      ts.isConditionalExpression(expr) &&
      (this.#isJsxLikeBranch(expr.whenTrue) ||
        this.#isJsxLikeBranch(expr.whenFalse))
    ) {
      const cond = this.#lowerUiCondExpr(expr.condition, activeItemVars);
      const thenChildren = this.#lowerUiBranchNodes(
        expr.whenTrue,
        activeItemVars,
      );
      const elseChildren = this.#lowerUiBranchNodes(
        expr.whenFalse,
        activeItemVars,
      );
      return [{
        kind: "cond",
        cond,
        thenChildren,
        ...(elseChildren.length > 0 ? { elseChildren } : {}),
      }];
    }

    if (
      ts.isBinaryExpression(expr) &&
      expr.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken &&
      this.#isJsxLikeBranch(expr.right)
    ) {
      const cond = this.#lowerUiCondExpr(expr.left, activeItemVars);
      const thenChildren = this.#lowerUiBranchNodes(expr.right, activeItemVars);
      return [{
        kind: "cond",
        cond,
        thenChildren,
      }];
    }

    return [{
      kind: "text",
      value: this.#lowerUiValueExpr(expr, activeItemVars),
    }];
  }

  #lowerUiElement(
    tagName: string,
    attributes: ts.JsxAttributes,
    children: readonly ts.JsxChild[],
    activeItemVars: ReadonlySet<string>,
  ): UiNode[] {
    if (tagName === "Companion" || tagName === "FirstScreenCompanion") {
      return [];
    }

    if (tagName === "cf-each") {
      let viewExpr: ts.Expression | undefined;
      let explicitKeyField: string | undefined;
      let explicitItemVar: string | undefined;
      let viewParams: Record<string, UiValueExpr> | undefined;
      let emptyChildren: UiNode[] | undefined;

      for (const prop of attributes.properties) {
        if (!ts.isJsxAttribute(prop)) continue;
        const name = prop.name.getText(this.#sourceFile);
        if (name === "view") {
          if (prop.initializer && ts.isStringLiteral(prop.initializer)) {
            viewExpr = prop.initializer;
          } else if (
            prop.initializer &&
            ts.isJsxExpression(prop.initializer) &&
            prop.initializer.expression
          ) {
            viewExpr = prop.initializer.expression;
          }
        } else if (name === "key" || name === "keyField") {
          explicitKeyField = this.#readJsxAttrString(prop);
        } else if (name === "item" || name === "as") {
          explicitItemVar = this.#readJsxAttrString(prop);
        } else if (
          name === "params" &&
          prop.initializer &&
          ts.isJsxExpression(prop.initializer) &&
          prop.initializer.expression
        ) {
          const obj = asObjectLiteral(prop.initializer.expression);
          if (obj) {
            const parsedParams = this.#lowerUiObjectRecord(obj, activeItemVars);
            if (Object.keys(parsedParams).length > 0) {
              viewParams = parsedParams;
            }
          }
        } else if (name === "empty" && prop.initializer) {
          if (ts.isStringLiteral(prop.initializer)) {
            if (prop.initializer.text.length > 0) {
              emptyChildren = [{
                kind: "text",
                value: { kind: "literal", value: prop.initializer.text },
              }];
            }
          } else if (
            ts.isJsxExpression(prop.initializer) &&
            prop.initializer.expression
          ) {
            const emptyNodes = this.#lowerUiBranchNodes(
              prop.initializer.expression,
              activeItemVars,
            );
            if (emptyNodes.length > 0) {
              emptyChildren = emptyNodes;
            }
          }
        }
      }

      if (viewExpr) this.#recordOperatorRef(viewExpr);
      const viewName = this.#resolveViewName(viewExpr);
      const keyField = explicitKeyField ??
        this.#inferViewPrimaryKeyField(viewExpr, viewName);

      let renderCb: ts.ArrowFunction | ts.FunctionExpression | undefined;
      for (const child of children) {
        if (ts.isJsxExpression(child) && child.expression) {
          const unwrapped = unwrapExpression(child.expression);
          if (
            ts.isArrowFunction(unwrapped) ||
            ts.isFunctionExpression(unwrapped)
          ) {
            renderCb = unwrapped;
            break;
          }
        }
      }

      let itemVar = explicitItemVar ?? "item";
      let loweredChildren: UiNode[] = [];
      if (renderCb && renderCb.body) {
        const firstParam = renderCb.parameters[0];
        if (firstParam && ts.isIdentifier(firstParam.name)) {
          itemVar = firstParam.name.text;
        }
        const nextItemVars = new Set(activeItemVars);
        nextItemVars.add(itemVar);
        loweredChildren = this.#lowerUiCallbackBodyNodes(
          renderCb.body,
          nextItemVars,
        );
      } else {
        const nextItemVars = new Set(activeItemVars);
        nextItemVars.add(itemVar);
        for (const child of children) {
          for (const item of this.#lowerUiChildNodes(child, nextItemVars)) {
            loweredChildren.push(item);
          }
        }
      }

      return [{
        kind: "repeat",
        viewName,
        ...(viewParams !== undefined ? { viewParams } : {}),
        itemVar,
        keyField,
        ...(emptyChildren !== undefined ? { emptyChildren } : {}),
        children: loweredChildren,
      }];
    }

    let pushedSurfaceId = false;
    for (const prop of attributes.properties) {
      if (!ts.isJsxAttribute(prop)) continue;
      const attrName = prop.name.getText(this.#sourceFile);
      if (
        attrName === "surfaceId" ||
        attrName === "data-ui-pattern" ||
        attrName === "data-ui-event-integrity" ||
        (tagName === "TrustedSurface" && attrName === "id")
      ) {
        const sid = this.#readJsxAttrString(prop);
        if (sid) {
          this.#trustedSurfaceStack.push(sid);
          pushedSurfaceId = true;
          break;
        }
      }
    }

    try {
      const attrsRecord: Record<string, UiValueExpr> = {};
      let uiStateBindKey: string | undefined;
      let onChangeSetUiStateKey: string | undefined;
      let onClick: UiActionSpec | undefined;
      let onSubmit: UiActionSpec | undefined;
      const isBindableInput = UI_BINDABLE_INPUT_TAGS.has(tagName);

      for (const prop of attributes.properties) {
        if (!ts.isJsxAttribute(prop)) continue;
        const rawName = prop.name.getText(this.#sourceFile);
        if (rawName === "key") continue;
        if (
          tagName === "TrustedSurface" &&
          (rawName === "source" || rawName === "data" || rawName === "id" ||
            rawName === "surfaceId")
        ) {
          continue;
        }

        if (!prop.initializer) {
          attrsRecord[rawName] = { kind: "literal", value: true };
          continue;
        }

        if (ts.isStringLiteral(prop.initializer)) {
          const normName = rawName === "className" ? "class" : rawName;
          attrsRecord[normName] = {
            kind: "literal",
            value: prop.initializer.text,
          };
          continue;
        }

        if (
          !ts.isJsxExpression(prop.initializer) ||
          !prop.initializer.expression
        ) {
          continue;
        }
        const attrExpr = unwrapExpression(prop.initializer.expression);

        if (
          rawName === "onClick" ||
          rawName === "onclick" ||
          rawName === "oncf-click"
        ) {
          onClick = this.#lowerUiActionSpec(
            attrExpr,
            attributes,
            activeItemVars,
          );
          continue;
        }

        if (
          rawName === "onSubmit" ||
          rawName === "onsubmit" ||
          rawName === "oncf-submit" ||
          rawName === "oncf-send"
        ) {
          onSubmit = this.#lowerUiActionSpec(
            attrExpr,
            attributes,
            activeItemVars,
          );
          continue;
        }

        if (
          rawName === "onInput" ||
          rawName === "onChange" ||
          rawName === "oninput" ||
          rawName === "onchange" ||
          rawName === "oncf-input" ||
          rawName === "oncf-change"
        ) {
          const boundKey = this.#extractBindUiStateKey(attrExpr);
          if (boundKey !== undefined) {
            onChangeSetUiStateKey = boundKey;
          }
          continue;
        }

        if (/^on([A-Z]|cf-|-)/.test(rawName)) {
          continue;
        }

        if (
          (rawName === "value" ||
            rawName === "$value" ||
            rawName === "checked" ||
            rawName === "$checked") &&
          isBindableInput
        ) {
          const uiStateSpec = this.#extractUiStateCall(attrExpr);
          if (uiStateSpec !== undefined) {
            uiStateBindKey = uiStateSpec.key;
            if (onChangeSetUiStateKey === undefined) {
              onChangeSetUiStateKey = uiStateSpec.key;
            }
            continue;
          }
          if (rawName.startsWith("$") && ts.isIdentifier(attrExpr)) {
            uiStateBindKey = attrExpr.text;
            if (onChangeSetUiStateKey === undefined) {
              onChangeSetUiStateKey = attrExpr.text;
            }
            continue;
          }
        }

        const normName = rawName === "className"
          ? "class"
          : rawName.startsWith("$")
          ? rawName.slice(1)
          : rawName;
        attrsRecord[normName] = this.#lowerUiValueExpr(
          attrExpr,
          activeItemVars,
        );
      }

      const loweredChildren: UiNode[] = [];
      for (const child of children) {
        for (const item of this.#lowerUiChildNodes(child, activeItemVars)) {
          loweredChildren.push(item);
        }
      }

      const tag = tagName === "TrustedSurface" ? "div" : tagName;
      const hasAttrs = Object.keys(attrsRecord).length > 0;
      return [{
        kind: "element",
        tag,
        ...(hasAttrs ? { attrs: attrsRecord } : {}),
        ...(uiStateBindKey !== undefined ? { uiStateBindKey } : {}),
        ...(onClick !== undefined ? { onClick } : {}),
        ...(onSubmit !== undefined ? { onSubmit } : {}),
        ...(onChangeSetUiStateKey !== undefined
          ? { onChangeSetUiStateKey }
          : {}),
        children: loweredChildren,
      }];
    } finally {
      if (pushedSurfaceId) {
        this.#trustedSurfaceStack.pop();
      }
    }
  }

  #extractUiStateCall(
    expr: ts.Expression,
  ): { readonly key: string; readonly fallback?: string } | undefined {
    const unwrapped = unwrapExpression(expr);
    if (
      !ts.isCallExpression(unwrapped) ||
      !ts.isIdentifier(unwrapped.expression) ||
      unwrapped.expression.text !== "uiState"
    ) {
      return undefined;
    }
    const key = readStringOrConst(unwrapped.arguments[0], this.#constStrings);
    if (key === undefined) return undefined;
    let fallback = readStringOrConst(
      unwrapped.arguments[1],
      this.#constStrings,
    );
    if (fallback === undefined && unwrapped.arguments[1]) {
      const lit = readScalarLiteral(unwrapped.arguments[1], this.#constScalars);
      if (lit !== undefined && lit !== null) {
        fallback = String(lit);
      }
    }
    if (
      fallback !== undefined &&
      key.length > 0 &&
      !(key in this.#initialUiState)
    ) {
      this.#initialUiState[key] = fallback;
    }
    return { key, ...(fallback !== undefined ? { fallback } : {}) };
  }

  #extractBindUiStateKey(expr: ts.Expression): string | undefined {
    const unwrapped = unwrapExpression(expr);
    if (
      ts.isCallExpression(unwrapped) &&
      ts.isIdentifier(unwrapped.expression) &&
      unwrapped.expression.text === "bindUiState"
    ) {
      return readStringOrConst(unwrapped.arguments[0], this.#constStrings);
    }
    return undefined;
  }

  #lowerUiObjectRecord(
    obj: ts.ObjectLiteralExpression,
    activeItemVars: ReadonlySet<string>,
  ): Record<string, UiValueExpr> {
    const out: Record<string, UiValueExpr> = {};
    for (const prop of obj.properties) {
      if (
        ts.isPropertyAssignment(prop) &&
        (ts.isIdentifier(prop.name) || ts.isStringLiteral(prop.name))
      ) {
        out[prop.name.text] = this.#lowerUiValueExpr(
          prop.initializer,
          activeItemVars,
        );
      } else if (ts.isShorthandPropertyAssignment(prop)) {
        out[prop.name.text] = this.#lowerUiValueExpr(
          prop.name,
          activeItemVars,
        );
      }
    }
    return out;
  }

  #lowerUiActionSpec(
    rawExpr: ts.Expression,
    elementAttrs: ts.JsxAttributes,
    activeItemVars: ReadonlySet<string>,
  ): UiActionSpec | undefined {
    let expr = unwrapExpression(rawExpr);
    if (ts.isArrowFunction(expr) || ts.isFunctionExpression(expr)) {
      if (!ts.isBlock(expr.body)) {
        expr = unwrapExpression(expr.body);
      } else {
        const firstStmt = expr.body.statements[0];
        if (firstStmt && ts.isExpressionStatement(firstStmt)) {
          expr = unwrapExpression(firstStmt.expression);
        } else if (
          firstStmt &&
          ts.isReturnStatement(firstStmt) &&
          firstStmt.expression
        ) {
          expr = unwrapExpression(firstStmt.expression);
        }
      }
    }

    if (ts.isIdentifier(expr)) {
      const manifest = this.#handlerManifestBySymbol.get(expr.text);
      const handlerName = manifest?.name ?? expr.text;
      const surfaceId = this.#resolveActionSurfaceId(
        undefined,
        elementAttrs,
        manifest,
      );
      const actionId = this.#resolveActionId(undefined, elementAttrs, manifest);
      return {
        kind: "dispatchHandler",
        handlerName,
        ...(surfaceId !== undefined ? { surfaceId } : {}),
        ...(actionId !== undefined ? { actionId } : {}),
        args: {},
      };
    }

    if (!ts.isCallExpression(expr)) return undefined;

    if (
      ts.isIdentifier(expr.expression) &&
      expr.expression.text === "setUiState"
    ) {
      const updatesObj = asObjectLiteral(expr.arguments[0]);
      const updates = updatesObj
        ? this.#lowerUiObjectRecord(updatesObj, activeItemVars)
        : {};
      return { kind: "setUiState", updates };
    }

    let calleeSymbol: string | undefined;
    if (ts.isIdentifier(expr.expression)) {
      calleeSymbol = expr.expression.text;
    } else if (
      ts.isPropertyAccessExpression(expr.expression) &&
      expr.expression.name.text === "send" &&
      ts.isIdentifier(expr.expression.expression)
    ) {
      calleeSymbol = expr.expression.expression.text;
    }
    if (!calleeSymbol) return undefined;

    const manifest = this.#handlerManifestBySymbol.get(calleeSymbol);
    const handlerName = manifest?.name ?? calleeSymbol;
    const argsObj = asObjectLiteral(expr.arguments[0]);
    const args = argsObj
      ? this.#lowerUiObjectRecord(argsObj, activeItemVars)
      : {};

    const uiOptsObj = asObjectLiteral(expr.arguments[1]);
    const clearKeys = uiOptsObj
      ? readStringArray(
        findObjectProp(uiOptsObj, "clearUiState"),
        this.#constStrings,
      )
      : [];
    const clearUiStateKeys = clearKeys.length > 0 ? clearKeys : undefined;

    const afterObj = uiOptsObj
      ? asObjectLiteral(findObjectProp(uiOptsObj, "setUiStateAfter"))
      : undefined;
    const afterUpdates = afterObj
      ? this.#lowerUiObjectRecord(afterObj, activeItemVars)
      : undefined;
    const setUiStateAfter = afterUpdates && Object.keys(afterUpdates).length > 0
      ? afterUpdates
      : undefined;

    const surfaceId = this.#resolveActionSurfaceId(
      uiOptsObj,
      elementAttrs,
      manifest,
    );
    const actionId = this.#resolveActionId(uiOptsObj, elementAttrs, manifest);

    return {
      kind: "dispatchHandler",
      handlerName,
      ...(surfaceId !== undefined ? { surfaceId } : {}),
      ...(actionId !== undefined ? { actionId } : {}),
      args,
      ...(clearUiStateKeys !== undefined ? { clearUiStateKeys } : {}),
      ...(setUiStateAfter !== undefined ? { setUiStateAfter } : {}),
    };
  }

  #resolveActionSurfaceId(
    uiOptsObj: ts.ObjectLiteralExpression | undefined,
    elementAttrs: ts.JsxAttributes,
    manifest: HandlerManifest | undefined,
  ): string | undefined {
    const explicitOpt = uiOptsObj
      ? readStringOrConst(
        findObjectProp(uiOptsObj, "surfaceId"),
        this.#constStrings,
      )
      : undefined;
    if (explicitOpt) return explicitOpt;
    const elemSurfaceAttr = this.#findJsxAttr(elementAttrs, "surfaceId") ??
      this.#findJsxAttr(elementAttrs, "data-ui-pattern") ??
      this.#findJsxAttr(elementAttrs, "data-ui-event-integrity");
    if (elemSurfaceAttr) {
      const val = this.#readJsxAttrString(elemSurfaceAttr);
      if (val) return val;
    }
    if (manifest?.trustedSurface?.surfaceId) {
      return manifest.trustedSurface.surfaceId;
    }
    if (this.#trustedSurfaceStack.length > 0) {
      return this.#trustedSurfaceStack[this.#trustedSurfaceStack.length - 1];
    }
    return undefined;
  }

  #resolveActionId(
    uiOptsObj: ts.ObjectLiteralExpression | undefined,
    elementAttrs: ts.JsxAttributes,
    manifest: HandlerManifest | undefined,
  ): string | undefined {
    const explicitOpt = uiOptsObj
      ? readStringOrConst(
        findObjectProp(uiOptsObj, "actionId"),
        this.#constStrings,
      )
      : undefined;
    if (explicitOpt) return explicitOpt;
    const elemActionAttr = this.#findJsxAttr(elementAttrs, "data-ui-action");
    if (elemActionAttr) {
      const val = this.#readJsxAttrString(elemActionAttr);
      if (val) return val;
    }
    return manifest?.trustedSurface?.actionId;
  }

  #lowerUiValueExpr(
    rawExpr: ts.Expression,
    activeItemVars: ReadonlySet<string>,
  ): UiValueExpr {
    const expr = unwrapExpression(rawExpr);

    const uiStateSpec = this.#extractUiStateCall(expr);
    if (uiStateSpec !== undefined) {
      return {
        kind: "uiState",
        key: uiStateSpec.key,
        ...(uiStateSpec.fallback !== undefined
          ? { fallback: uiStateSpec.fallback }
          : {}),
      };
    }

    if (ts.isCallExpression(expr)) {
      if (ts.isIdentifier(expr.expression)) {
        if (expr.expression.text === "viewCount") {
          const target = expr.arguments[0];
          if (target) this.#recordOperatorRef(target);
          return {
            kind: "viewCount",
            viewName: this.#resolveViewName(target),
          };
        }
        if (expr.expression.text === "String" && expr.arguments[0]) {
          return this.#lowerUiValueExpr(expr.arguments[0], activeItemVars);
        }
        if (expr.expression.text === "Boolean" && expr.arguments[0]) {
          return {
            kind: "ternary",
            cond: this.#lowerUiCondExpr(expr.arguments[0], activeItemVars),
            whenTrue: { kind: "literal", value: true },
            whenFalse: { kind: "literal", value: false },
          };
        }
      }
      if (
        ts.isPropertyAccessExpression(expr.expression) &&
        expr.expression.name.text === "toString" &&
        expr.arguments.length === 0
      ) {
        return this.#lowerUiValueExpr(
          expr.expression.expression,
          activeItemVars,
        );
      }
    }

    if (
      expr.kind === ts.SyntaxKind.NullKeyword ||
      (ts.isIdentifier(expr) && expr.text === "undefined")
    ) {
      return { kind: "literal", value: null };
    }
    const boolVal = readBooleanValue(expr);
    if (boolVal !== undefined) {
      return { kind: "literal", value: boolVal };
    }
    const strVal = readStringValue(expr);
    if (strVal !== undefined) {
      return { kind: "literal", value: strVal };
    }
    if (
      ts.isNumericLiteral(expr) ||
      (ts.isPrefixUnaryExpression(expr) &&
        expr.operator === ts.SyntaxKind.MinusToken &&
        ts.isNumericLiteral(expr.operand))
    ) {
      const numVal = readNumberValue(expr);
      if (numVal !== undefined) {
        return { kind: "literal", value: numVal };
      }
    }
    if (
      ts.isBigIntLiteral(expr) ||
      (ts.isPrefixUnaryExpression(expr) &&
        expr.operator === ts.SyntaxKind.MinusToken &&
        ts.isBigIntLiteral(expr.operand))
    ) {
      const bigLit = readScalarLiteral(expr);
      if (bigLit !== undefined) {
        return { kind: "literal", value: constScalarToUiLiteral(bigLit) };
      }
    }

    if (ts.isTemplateExpression(expr)) {
      const parts: UiValueExpr[] = [];
      if (expr.head.text.length > 0) {
        parts.push({ kind: "literal", value: expr.head.text });
      }
      for (const span of expr.templateSpans) {
        parts.push(this.#lowerUiValueExpr(span.expression, activeItemVars));
        if (span.literal.text.length > 0) {
          parts.push({ kind: "literal", value: span.literal.text });
        }
      }
      if (parts.length === 0) return { kind: "literal", value: "" };
      if (parts.length === 1) return parts[0];
      return { kind: "concat", parts };
    }

    if (
      ts.isPrefixUnaryExpression(expr) &&
      expr.operator === ts.SyntaxKind.ExclamationToken
    ) {
      return {
        kind: "ternary",
        cond: this.#lowerUiCondExpr(expr, activeItemVars),
        whenTrue: { kind: "literal", value: true },
        whenFalse: { kind: "literal", value: false },
      };
    }

    if (ts.isBinaryExpression(expr)) {
      const opKind = expr.operatorToken.kind;
      if (opKind === ts.SyntaxKind.PlusToken) {
        const leftVal = this.#lowerUiValueExpr(expr.left, activeItemVars);
        const rightVal = this.#lowerUiValueExpr(expr.right, activeItemVars);
        const parts: UiValueExpr[] = [
          ...(leftVal.kind === "concat" ? leftVal.parts : [leftVal]),
          ...(rightVal.kind === "concat" ? rightVal.parts : [rightVal]),
        ];
        return { kind: "concat", parts };
      }
      if (
        opKind === ts.SyntaxKind.BarBarToken ||
        opKind === ts.SyntaxKind.QuestionQuestionToken
      ) {
        const leftVal = this.#lowerUiValueExpr(expr.left, activeItemVars);
        const rightVal = this.#lowerUiValueExpr(expr.right, activeItemVars);
        const candidates: UiValueExpr[] = [
          ...(leftVal.kind === "coalesce" ? leftVal.candidates : [leftVal]),
          ...(rightVal.kind === "coalesce" ? rightVal.candidates : [rightVal]),
        ];
        return { kind: "coalesce", candidates };
      }
      if (
        opKind === ts.SyntaxKind.EqualsEqualsEqualsToken ||
        opKind === ts.SyntaxKind.EqualsEqualsToken ||
        opKind === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
        opKind === ts.SyntaxKind.ExclamationEqualsToken ||
        opKind === ts.SyntaxKind.GreaterThanToken ||
        opKind === ts.SyntaxKind.GreaterThanEqualsToken ||
        opKind === ts.SyntaxKind.LessThanToken ||
        opKind === ts.SyntaxKind.LessThanEqualsToken ||
        opKind === ts.SyntaxKind.AmpersandAmpersandToken
      ) {
        return {
          kind: "ternary",
          cond: this.#lowerUiCondExpr(expr, activeItemVars),
          whenTrue: { kind: "literal", value: true },
          whenFalse: { kind: "literal", value: false },
        };
      }
    }

    if (ts.isConditionalExpression(expr)) {
      return {
        kind: "ternary",
        cond: this.#lowerUiCondExpr(expr.condition, activeItemVars),
        whenTrue: this.#lowerUiValueExpr(expr.whenTrue, activeItemVars),
        whenFalse: this.#lowerUiValueExpr(expr.whenFalse, activeItemVars),
      };
    }

    if (ts.isPropertyAccessExpression(expr)) {
      const recv = unwrapExpression(expr.expression);
      const fieldName = expr.name.text;
      if (ts.isIdentifier(recv)) {
        if (activeItemVars.has(recv.text)) {
          return { kind: "field", itemVar: recv.text, field: fieldName };
        }
        if (
          fieldName === "length" &&
          (this.#viewManifestBySymbol.has(recv.text) ||
            this.#bindingOperators.has(recv.text))
        ) {
          this.#recordOperatorRef(recv);
          return {
            kind: "viewCount",
            viewName: this.#resolveViewName(recv),
          };
        }
        return { kind: "field", itemVar: recv.text, field: fieldName };
      }
      if (fieldName === "length") {
        return {
          kind: "length",
          target: this.#lowerUiValueExpr(recv, activeItemVars),
        };
      }
      return { kind: "field", field: fieldName };
    }

    if (ts.isIdentifier(expr)) {
      if (!activeItemVars.has(expr.text)) {
        if (this.#constStrings.has(expr.text)) {
          return {
            kind: "literal",
            value: this.#constStrings.get(expr.text)!,
          };
        }
        if (this.#constScalars.has(expr.text)) {
          return {
            kind: "literal",
            value: constScalarToUiLiteral(this.#constScalars.get(expr.text)!),
          };
        }
      }
      return { kind: "field", field: expr.text };
    }

    return { kind: "literal", value: "" };
  }

  #lowerUiCondExpr(
    rawExpr: ts.Expression,
    activeItemVars: ReadonlySet<string>,
  ): UiCondExpr {
    const expr = unwrapExpression(rawExpr);

    if (
      ts.isPrefixUnaryExpression(expr) &&
      expr.operator === ts.SyntaxKind.ExclamationToken
    ) {
      return {
        kind: "not",
        inner: this.#lowerUiCondExpr(expr.operand, activeItemVars),
      };
    }

    if (
      ts.isCallExpression(expr) &&
      ts.isIdentifier(expr.expression) &&
      expr.expression.text === "Boolean" &&
      expr.arguments[0]
    ) {
      return this.#lowerUiCondExpr(expr.arguments[0], activeItemVars);
    }

    if (ts.isBinaryExpression(expr)) {
      const opKind = expr.operatorToken.kind;
      if (
        opKind === ts.SyntaxKind.AmpersandAmpersandToken ||
        opKind === ts.SyntaxKind.BarBarToken
      ) {
        const logicOp = opKind === ts.SyntaxKind.AmpersandAmpersandToken
          ? "and"
          : "or";
        const leftCond = this.#lowerUiCondExpr(expr.left, activeItemVars);
        const rightCond = this.#lowerUiCondExpr(expr.right, activeItemVars);
        const items: UiCondExpr[] = [
          ...(leftCond.kind === "logic" && leftCond.op === logicOp
            ? leftCond.items
            : [leftCond]),
          ...(rightCond.kind === "logic" && rightCond.op === logicOp
            ? rightCond.items
            : [rightCond]),
        ];
        return { kind: "logic", op: logicOp, items };
      }

      let cmpOp: "eq" | "neq" | "gt" | "gte" | "lt" | "lte" | undefined;
      switch (opKind) {
        case ts.SyntaxKind.EqualsEqualsEqualsToken:
        case ts.SyntaxKind.EqualsEqualsToken:
          cmpOp = "eq";
          break;
        case ts.SyntaxKind.ExclamationEqualsEqualsToken:
        case ts.SyntaxKind.ExclamationEqualsToken:
          cmpOp = "neq";
          break;
        case ts.SyntaxKind.GreaterThanToken:
          cmpOp = "gt";
          break;
        case ts.SyntaxKind.GreaterThanEqualsToken:
          cmpOp = "gte";
          break;
        case ts.SyntaxKind.LessThanToken:
          cmpOp = "lt";
          break;
        case ts.SyntaxKind.LessThanEqualsToken:
          cmpOp = "lte";
          break;
        default:
          break;
      }
      if (cmpOp !== undefined) {
        return {
          kind: "cmp",
          op: cmpOp,
          lhs: this.#lowerUiValueExpr(expr.left, activeItemVars),
          rhs: this.#lowerUiValueExpr(expr.right, activeItemVars),
        };
      }
    }

    return {
      kind: "truthy",
      value: this.#lowerUiValueExpr(expr, activeItemVars),
    };
  }
}

interface ActiveViewContext {
  readonly params: readonly HandlerParamDescriptor[];
  readonly envIdentName?: string;
  readonly envAliases: ReadonlyMap<string, string>;
}

/**
 * Helper for `compilePatternSource()`, which parses an aggregate measure kind
 * literal into an `AggregateMeasureSpec["kind"]`.
 */
function parseAggregateMeasureKind(
  raw: string | undefined,
): AggregateMeasureSpec["kind"] {
  switch (raw) {
    case "count":
    case "sum_i64":
    case "sum_decimal128":
    case "min_i64":
    case "max_i64":
    case "min_utf8":
    case "max_utf8":
    case "string_agg":
      return raw;
    default:
      return "count";
  }
}

/**
 * Helper for `compilePatternSource()`, which maps an `AggregateMeasureSpec`
 * kind to its output `ColumnKind`.
 */
function measureKindToColumnKind(
  kind: AggregateMeasureSpec["kind"],
): ColumnKind {
  switch (kind) {
    case "count":
    case "sum_i64":
    case "min_i64":
    case "max_i64":
      return "i64";
    case "sum_decimal128":
      return "decimal128";
    case "min_utf8":
    case "max_utf8":
    case "string_agg":
      return "utf8";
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
  const confClassesById = new Map<ConfClassId, ConfClassSpec>();
  const wishBindingsByAlias = new Map<string, WishBindingSpec>();

  const collectConfClasses = (node: ts.Node): void => {
    if (
      ts.isVariableDeclaration(node) &&
      node.initializer
    ) {
      const init = unwrapExpression(node.initializer);
      if (
        ts.isCallExpression(init) &&
        ts.isIdentifier(init.expression) &&
        init.expression.text === "defineConfClass"
      ) {
        const id = readNumberValue(init.arguments[0], constScalars);
        const atoms = readStringArray(init.arguments[1], constStrings);
        if (id !== undefined) {
          confClassesById.set(id, { id, atoms });
          if (ts.isIdentifier(node.name)) {
            constScalars.set(node.name.text, id);
          }
        }
        return;
      }
    }
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "defineConfClass"
    ) {
      const id = readNumberValue(node.arguments[0], constScalars);
      const atoms = readStringArray(node.arguments[1], constStrings);
      if (id !== undefined) {
        confClassesById.set(id, { id, atoms });
      }
      return;
    }
    ts.forEachChild(node, collectConfClasses);
  };
  collectConfClasses(sourceFile);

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
  const handlerManifestBySymbol = new Map<string, HandlerManifest>();
  const views: ViewManifest[] = [];
  const viewManifestBySymbol = new Map<string, ViewManifest>();
  const surfaces: UiSurfaceManifest[] = [];
  const pendingJsxRoots: (
    | ts.JsxElement
    | ts.JsxSelfClosingElement
    | ts.JsxFragment
  )[] = [];
  const rules: RuleManifest[] = [];
  const legacyNodes: LegacyCompartmentNode[] = [];
  const diagnostics: CompileDiagnostic[] = [];
  const loweredBuilderCalls = new Set<ts.CallExpression>();
  const activeViewContexts: ActiveViewContext[] = [];

  let nextRelationId = 1;
  let nextSynthRelId = 9000;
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

  const emitUnresolvedSecurityPolicy = (
    propName: string,
    targetNode: ts.Node,
    ownerName: string,
  ): void => {
    addDiagnostic({
      code: "UNRESOLVED_SECURITY_POLICY",
      severity: "error",
      file: options.file,
      line: lineOf(targetNode),
      message:
        `Security policy \`${propName}\` on \`${ownerName}\` could not be ` +
        "statically resolved at compile time.",
    });
  };

  const parseManifestParams = (
    paramsExpr: ts.Expression | undefined,
  ): HandlerParamDescriptor[] => {
    const params: HandlerParamDescriptor[] = [];
    if (!paramsExpr) return params;
    const unwrappedParams = unwrapExpression(paramsExpr);
    if (!ts.isArrayLiteralExpression(unwrappedParams)) return params;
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
      const pOptional = readBooleanValue(findObjectProp(pObj, "optional")) ??
        false;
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
    return params;
  };

  const registerRelation = (
    symbolName: string | undefined,
    tableKind: "relation" | "statement",
    typeArgs: ts.NodeArray<ts.TypeNode> | undefined,
    args: ts.NodeArray<ts.Expression> | undefined,
    foreignSource?: {
      readonly spaceAlias: string;
      readonly viewName: string;
    },
  ): RelationSchema => {
    const firstArg = args?.[0];
    const secondArg = args?.[1];
    const explicitName = readStringOrConst(firstArg, constStrings);
    const configObj = asObjectLiteral(secondArg) ?? asObjectLiteral(firstArg);

    const explicitRelationId = configObj
      ? readNumberValue(findObjectProp(configObj, "relationId"), constScalars)
      : undefined;
    const relationId = allocRelationId(explicitRelationId);
    const descriptorId = (configObj
      ? readNumberValue(
        findObjectProp(configObj, "descriptorId"),
        constScalars,
      )
      : undefined) ?? 1;

    const name = explicitName ??
      (configObj
        ? readStringOrConst(findObjectProp(configObj, "name"), constStrings)
        : undefined) ??
      symbolName ??
      `rel_${relationId}`;

    const skipProp = configObj
      ? findObjectProp(configObj, "skipPolicy")
      : undefined;
    const skipPolicyRaw = readStringOrConst(skipProp, constStrings);
    if (
      !isOmittedPolicyExpr(skipProp) &&
      skipPolicyRaw !== "audited" &&
      skipPolicyRaw !== "forbidden"
    ) {
      emitUnresolvedSecurityPolicy("skipPolicy", skipProp!, name);
    }
    const skipPolicy: SkipPolicy = skipPolicyRaw === "audited"
      ? "audited"
      : skipPolicyRaw === "forbidden"
      ? "forbidden"
      : foreignSource !== undefined
      ? "audited"
      : "forbidden";

    const maxExProp = configObj
      ? findObjectProp(configObj, "sharedPartitionMaxExistenceConfId")
      : undefined;
    const explicitMaxExistenceConf = readNumberValue(maxExProp, constScalars);
    if (
      !isOmittedPolicyExpr(maxExProp) && explicitMaxExistenceConf === undefined
    ) {
      emitUnresolvedSecurityPolicy(
        "sharedPartitionMaxExistenceConfId",
        maxExProp!,
        name,
      );
    }
    const declConfProp = configObj
      ? findObjectProp(configObj, "declaredConfId")
      : undefined;
    const explicitDeclaredConf = readNumberValue(declConfProp, constScalars);
    if (
      !isOmittedPolicyExpr(declConfProp) && explicitDeclaredConf === undefined
    ) {
      emitUnresolvedSecurityPolicy("declaredConfId", declConfProp!, name);
    }
    const maxExistenceConf: ConfClassId = explicitMaxExistenceConf ??
      explicitDeclaredConf ??
      0;

    const announcedAcrossSpaces =
      (configObj
        ? readBooleanValue(findObjectProp(configObj, "announcedAcrossSpaces"))
        : undefined) ?? false;

    const wapProp = configObj
      ? findObjectProp(configObj, "writeAuthorizedPrincipals")
      : undefined;
    const strictWap = readStrictStringArray(wapProp, constStrings);
    if (!isOmittedPolicyExpr(wapProp) && strictWap === undefined) {
      emitUnresolvedSecurityPolicy("writeAuthorizedPrincipals", wapProp!, name);
    }
    const writeAuthorizedPrincipals = foreignSource !== undefined
      ? []
      : strictWap ?? [];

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
              constScalars,
            );
            const colConfProp = findObjectProp(init, "declaredConfId");
            declaredConfId = readNumberValue(colConfProp, constScalars);
            if (
              !isOmittedPolicyExpr(colConfProp) &&
              declaredConfId === undefined
            ) {
              emitUnresolvedSecurityPolicy(
                "declaredConfId",
                colConfProp!,
                `${name}.${colName}`,
              );
            }
            const colFloorProp = findObjectProp(init, "requiredIntegFloor");
            const strictColFloor = readStrictStringArray(
              colFloorProp,
              constStrings,
            );
            if (
              !isOmittedPolicyExpr(colFloorProp) &&
              strictColFloor === undefined
            ) {
              emitUnresolvedSecurityPolicy(
                "requiredIntegFloor",
                colFloorProp!,
                `${name}.${colName}`,
              );
            }
            if (strictColFloor && strictColFloor.length > 0) {
              requiredIntegFloor = strictColFloor;
            }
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
      const colExpr = findObjectProp(configObj, colPropName);
      const presentExpr = !isOmittedPolicyExpr(slotExpr)
        ? slotExpr
        : !isOmittedPolicyExpr(colExpr)
        ? colExpr
        : undefined;
      if (presentExpr === undefined) return undefined;
      const presentProp = presentExpr === slotExpr ? slotPropName : colPropName;
      const slotNum = readNumberValue(slotExpr, constScalars);
      if (
        slotNum !== undefined &&
        Number.isInteger(slotNum) &&
        slotNum >= 0 &&
        slotNum < columns.length
      ) {
        return slotNum;
      }
      const colName = readStringOrConst(
        slotExpr ?? colExpr,
        constStrings,
      );
      if (colName !== undefined) {
        const matched = columns.find((c) => c.name === colName);
        if (matched !== undefined) return matched.slotId;
      }
      emitUnresolvedSecurityPolicy(presentProp, presentExpr, name);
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
          subjectSlot: readNumberValue(
            findObjectProp(directLayoutObj, "subjectSlot"),
            constScalars,
          ) ?? 0,
          targetSlot: readNumberValue(
            findObjectProp(directLayoutObj, "targetSlot"),
            constScalars,
          ) ?? 0,
          issuerSlot: readNumberValue(
            findObjectProp(directLayoutObj, "issuerSlot"),
            constScalars,
          ) ?? 0,
          idSlot: readNumberValue(
            findObjectProp(directLayoutObj, "idSlot"),
            constScalars,
          ) ?? 0,
          payloadSlot: readNumberValue(
            findObjectProp(directLayoutObj, "payloadSlot"),
            constScalars,
          ) ?? 0,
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
      ...(explicitDeclaredConf !== undefined
        ? { declaredConfId: explicitDeclaredConf }
        : {}),
      sharedPartitionMaxExistenceConfId: maxExistenceConf,
      announcedAcrossSpaces,
      writeAuthorizedPrincipals,
      ...(ownerPrincipalSlot !== undefined ? { ownerPrincipalSlot } : {}),
      ...(recipientPrincipalSlot !== undefined
        ? { recipientPrincipalSlot }
        : {}),
      ...(stampAuthoredByCaller !== undefined ? { stampAuthoredByCaller } : {}),
      ...(stampRepresentsCaller !== undefined ? { stampRepresentsCaller } : {}),
      ...(foreignSource !== undefined ? { foreignSource } : {}),
      ...(statementKeyLayout !== undefined ? { statementKeyLayout } : {}),
    };

    relations.push(schema);
    relationsById.set(schema.relationId, schema);
    relationsByName.set(name, schema);
    if (symbolName) relationsByName.set(symbolName, schema);
    return schema;
  };

  // First pass: collect all declared Relation / WishRelation / Statement schemas.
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
        if (callee === "defineWishRelation") {
          const wishSpecObj = asObjectLiteral(init.arguments[1]) ??
            asObjectLiteral(init.arguments[0]);
          const spaceAlias = (wishSpecObj
            ? readStringOrConst(
              findObjectProp(wishSpecObj, "spaceAlias"),
              constStrings,
            )
            : undefined) ?? "wish";
          const wishQuery = (wishSpecObj
            ? readStringOrConst(
              findObjectProp(wishSpecObj, "wishQuery"),
              constStrings,
            )
            : undefined) ?? spaceAlias;
          const viewName = (wishSpecObj
            ? readStringOrConst(
              findObjectProp(wishSpecObj, "viewName"),
              constStrings,
            )
            : undefined) ?? "default";
          if (!wishBindingsByAlias.has(spaceAlias)) {
            wishBindingsByAlias.set(spaceAlias, {
              alias: spaceAlias,
              query: wishQuery,
            });
          }
          registerRelation(
            symbolName,
            "relation",
            init.typeArguments ??
              (node.type && ts.isTypeReferenceNode(node.type)
                ? node.type.typeArguments
                : undefined),
            init.arguments,
            { spaceAlias, viewName },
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
    if (unwrapped.unsupportedPolicyWrapper !== undefined) {
      addDiagnostic({
        code: "UNSUPPORTED_TYPE_POLICY_WRAPPER",
        severity: "error",
        file: options.file,
        line: lineOf(field.typeNode ?? sourceFile),
        message: `Field \`${field.name}\` uses type-level CFC wrapper ` +
          `\`${unwrapped.unsupportedPolicyWrapper}\` without an explicit ` +
          "`defineRelation` or `defineHandler` policy.",
      });
    }
    if (unwrapped.isStream || unwrapped.isSessionScoped) return;
    if (
      requireExplicitWrapper &&
      !unwrapped.ownerProtected &&
      !unwrapped.isStatement
    ) {
      return;
    }

    const isStatement = unwrapped.isStatement;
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
        skipPolicy: "audited",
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
      (code, message, severity = "error") =>
        addDiagnostic({
          code,
          severity,
          file: options.file,
          line: lineOf(callNode),
          message,
        }),
    );
    const ssaFn = emitter.lowerFunction(fn, name, role, lowerOpts);
    if (emitter.unsupportedReasons.length > 0) {
      emitLegacy(fn, emitter.unsupportedReasons[0], callNode, kind);
      return undefined;
    }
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
   * `.innerJoin`, `.leftJoin`, `.withAspect`, `.withAspects`, `.aggregate`,
   * `.topK`, `.orderBy`, `.sort`, `.limit`, `.slice`, or `.distinct`),
   * returning its `OperatorMeta` when `expr` represents a query.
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

  const countOperatorConsumers = (targetOpId: string): number => {
    let count = 0;
    for (const op of operators) {
      if (
        (op.kind === "filter" ||
          op.kind === "map_project" ||
          op.kind === "aggregate" ||
          op.kind === "top_k" ||
          op.kind === "distinct") &&
        op.inputId === targetOpId
      ) {
        count += 1;
      } else if (
        (op.kind === "inner_join" || op.kind === "left_join") &&
        (op.leftInputId === targetOpId || op.rightInputId === targetOpId)
      ) {
        count += op.leftInputId === targetOpId && op.rightInputId === targetOpId
          ? 2
          : 1;
      } else if (
        op.kind === "left_aspect_join" &&
        op.leftInputId === targetOpId
      ) {
        count += 1;
      }
    }
    for (const boundMeta of bindingOperators.values()) {
      if (boundMeta.operatorId === targetOpId) {
        count += 2;
      }
    }
    return count;
  };

  /**
   * Inserts a pre-join `top_k` immediately below a `1-to-(0..1)` primary-key
   * `left_join` inside `defineView` whenever the outer `top_k` orders by an
   * unmodified left-input slot.
   */
  const tryPushDownTopKPastPrimaryKeyLeftJoin = (
    upstreamOpId: string,
    orderBySlot: SlotId,
    direction: "asc" | "desc",
    limitVal: number,
  ): void => {
    if (
      insideDefineViewDepth <= 0 ||
      !Number.isInteger(limitVal) ||
      limitVal <= 0 ||
      limitVal >= 0x7fff_ffff
    ) {
      return;
    }
    if (countOperatorConsumers(upstreamOpId) !== 0) {
      return;
    }

    const upstreamOp = operators.find((o) => o.operatorId === upstreamOpId);
    let mapOp:
      | Extract<GraphOperator, { readonly kind: "map_project" }>
      | undefined;
    let joinOp:
      | Extract<GraphOperator, { readonly kind: "left_join" }>
      | undefined;
    if (upstreamOp?.kind === "map_project") {
      const candidateJoin = operators.find(
        (o) => o.operatorId === upstreamOp.inputId,
      );
      if (
        candidateJoin?.kind !== "left_join" ||
        countOperatorConsumers(candidateJoin.operatorId) !== 1
      ) {
        return;
      }
      mapOp = upstreamOp;
      joinOp = candidateJoin;
    } else if (upstreamOp?.kind === "left_join") {
      joinOp = upstreamOp;
    } else {
      return;
    }

    const rightOp = operators.find(
      (o) => o.operatorId === joinOp.rightInputId,
    );
    if (rightOp?.kind !== "scan") {
      return;
    }
    const rightRel = relationsById.get(rightOp.relationId);
    if (!rightRel || rightRel.primaryKeyFieldUids.length !== 1) {
      return;
    }
    const rightKeyCol = rightRel.columns[joinOp.rightKeySlot];
    if (
      !rightKeyCol ||
      rightKeyCol.fieldUid !== rightRel.primaryKeyFieldUids[0]
    ) {
      return;
    }

    const leftMeta = operatorsById.get(joinOp.leftInputId);
    const leftSchema = leftMeta?.relationSchema;
    const leftColCount = leftSchema?.columns.length ?? 0;
    if (!leftMeta || !leftSchema || leftColCount <= 0) {
      return;
    }

    let leftOrderSlot: SlotId;
    if (mapOp === undefined) {
      if (orderBySlot < 0 || orderBySlot >= leftColCount) {
        return;
      }
      leftOrderSlot = orderBySlot;
    } else {
      const mapMeta = operatorsById.get(mapOp.operatorId);
      const projFn = functions.find((f) => f.name === mapOp.projectFn);
      if (!projFn) {
        return;
      }
      if (projFn.instructions.some((inst) => inst.op === "assert_true")) {
        return;
      }
      const retInsts = projFn.instructions.filter((inst) => inst.op === "ret");
      if (
        retInsts.length !== 1 ||
        projFn.instructions[projFn.instructions.length - 1]?.op !== "ret"
      ) {
        return;
      }
      const defByReg = new Map<number, SsaInstruction>();
      const writeCount = new Map<number, number>();
      for (const inst of projFn.instructions) {
        if ("dst" in inst && typeof inst.dst === "number") {
          defByReg.set(inst.dst, inst);
          writeCount.set(inst.dst, (writeCount.get(inst.dst) ?? 0) + 1);
        }
      }
      const unwrapSingleDef = (reg: number): SsaInstruction | undefined => {
        let cur = reg;
        for (let hop = 0; hop < 16; hop++) {
          if (writeCount.get(cur) !== 1) {
            return undefined;
          }
          const inst = defByReg.get(cur);
          if (inst?.op === "select" && inst.whenTrueReg === inst.whenFalseReg) {
            cur = inst.whenTrueReg;
            continue;
          }
          return inst;
        }
        return undefined;
      };

      const makeTupleInst = unwrapSingleDef(retInsts[0].src);
      if (makeTupleInst?.op !== "make_tuple") {
        return;
      }
      const slotEntry = makeTupleInst.slotValues.find(
        (sv) => sv.slotId === orderBySlot,
      );
      if (!slotEntry) {
        return;
      }
      const tupleGetInst = unwrapSingleDef(slotEntry.reg);
      if (tupleGetInst?.op !== "tuple_get") {
        return;
      }
      const argInst = unwrapSingleDef(tupleGetInst.tupleReg);
      if (
        argInst?.op !== "load_arg" ||
        argInst.argIndex !== 0 ||
        argInst.expectedType !== "tuple"
      ) {
        return;
      }
      if (tupleGetInst.slotId < 0 || tupleGetInst.slotId >= leftColCount) {
        return;
      }
      const leftColKind = leftSchema.columns[tupleGetInst.slotId]?.kind;
      const outColKind = mapMeta?.relationSchema?.columns[orderBySlot]?.kind;
      if (
        !leftColKind ||
        (outColKind !== undefined && leftColKind !== outColKind)
      ) {
        return;
      }
      leftOrderSlot = tupleGetInst.slotId;
    }

    const existingLeftOp = operators.find(
      (o) => o.operatorId === joinOp.leftInputId,
    );
    if (
      existingLeftOp?.kind === "top_k" &&
      existingLeftOp.orderBySlot === leftOrderSlot &&
      existingLeftOp.direction === direction &&
      existingLeftOp.limit <= limitVal
    ) {
      return;
    }

    const joinIdx = operators.findIndex(
      (o) => o.operatorId === joinOp.operatorId,
    );
    if (joinIdx < 0) {
      return;
    }
    const preTopKId = `op_${nextOpId++}`;
    const preTopKOp: GraphOperator = {
      kind: "top_k",
      operatorId: preTopKId,
      inputId: joinOp.leftInputId,
      orderBySlot: leftOrderSlot,
      direction,
      limit: limitVal,
    };
    operators.splice(joinIdx, 0, preTopKOp);
    operators[joinIdx + 1] = {
      ...joinOp,
      leftInputId: preTopKId,
    };
    operatorsById.set(preTopKId, {
      operatorId: preTopKId,
      baseRelationId: leftMeta.baseRelationId,
      relationSchema: leftMeta.relationSchema,
      attachedAspectIds: leftMeta.attachedAspectIds,
      isBounded: true,
    });
  };

  /**
   * Extracts row-invariant equality disjuncts (`1..4` disjuncts) from a
   * `.filter(...)` predicate directly consuming `scan(localRel)` and compiles
   * standalone `TypedSsaFunction` key kernels without a leading `tuple`
   * parameter.
   */
  const tryCompileFilterIndexEqDisjuncts = (
    cb: FunctionLike,
    upstream: OperatorMeta,
    activeView: ActiveViewContext | undefined,
  ):
    | readonly {
      readonly slot: SlotId;
      readonly keyFn: string;
      readonly primaryKeyIsSlot0?: boolean;
    }[]
    | undefined => {
    const upstreamOp = operators.find(
      (o) => o.operatorId === upstream.operatorId,
    );
    if (upstreamOp?.kind !== "scan") {
      return undefined;
    }
    const localRel = relationsById.get(upstreamOp.relationId);
    if (!localRel || localRel.foreignSource !== undefined) {
      return undefined;
    }
    const rowParam = cb.parameters[0];
    if (!rowParam || !ts.isIdentifier(rowParam.name) || !cb.body) {
      return undefined;
    }
    const rowIdent = rowParam.name.text;
    const disallowedRowNames = new Set<string>([rowIdent]);

    const collectBoundPatternNames = (
      pat: ts.BindingName,
      target: Set<string>,
    ): void => {
      if (ts.isIdentifier(pat)) {
        target.add(pat.text);
        return;
      }
      for (const el of pat.elements) {
        if (!ts.isOmittedExpression(el)) {
          collectBoundPatternNames(el.name, target);
        }
      }
    };

    const collectReferencedIdents = (
      node: ts.Node,
      target: Set<string>,
    ): void => {
      const visit = (n: ts.Node): void => {
        if (ts.isIdentifier(n)) {
          if (ts.isPropertyAccessExpression(n.parent) && n.parent.name === n) {
            return;
          }
          if (ts.isPropertyAssignment(n.parent) && n.parent.name === n) {
            return;
          }
          target.add(n.text);
          return;
        }
        ts.forEachChild(n, visit);
      };
      visit(node);
    };

    const exprReferencesNames = (
      node: ts.Node,
      names: ReadonlySet<string>,
    ): boolean => {
      let found = false;
      const visit = (n: ts.Node): void => {
        if (found) return;
        if (ts.isIdentifier(n)) {
          if (ts.isPropertyAccessExpression(n.parent) && n.parent.name === n) {
            return;
          }
          if (ts.isPropertyAssignment(n.parent) && n.parent.name === n) {
            return;
          }
          if (names.has(n.text)) {
            found = true;
          }
          return;
        }
        ts.forEachChild(n, visit);
      };
      visit(node);
      return found;
    };

    const exprHasSideEffectOrMutation = (node: ts.Node): boolean => {
      let bad = false;
      const visit = (n: ts.Node): void => {
        if (bad) return;
        if (
          (ts.isPrefixUnaryExpression(n) || ts.isPostfixUnaryExpression(n)) &&
          (n.operator === ts.SyntaxKind.PlusPlusToken ||
            n.operator === ts.SyntaxKind.MinusMinusToken)
        ) {
          bad = true;
          return;
        }
        if (
          ts.isBinaryExpression(n) &&
          n.operatorToken.kind >= ts.SyntaxKind.FirstAssignment &&
          n.operatorToken.kind <= ts.SyntaxKind.LastAssignment
        ) {
          bad = true;
          return;
        }
        if (
          ts.isCallExpression(n) &&
          ts.isIdentifier(n.expression) &&
          n.expression.text === "assert"
        ) {
          bad = true;
          return;
        }
        ts.forEachChild(n, visit);
      };
      visit(node);
      return bad;
    };

    const invariantConsts: {
      readonly name: string;
      readonly stmt: ts.VariableStatement;
      readonly init: ts.Expression;
    }[] = [];
    let retExpr: ts.Expression | undefined;
    if (ts.isBlock(cb.body)) {
      const stmts = cb.body.statements;
      if (stmts.length === 0) return undefined;
      const lastStmt = stmts[stmts.length - 1];
      if (!ts.isReturnStatement(lastStmt) || !lastStmt.expression) {
        return undefined;
      }
      retExpr = lastStmt.expression;
      for (let i = 0; i < stmts.length - 1; i++) {
        const st = stmts[i];
        if (
          !ts.isVariableStatement(st) ||
          (st.declarationList.flags & ts.NodeFlags.Const) === 0
        ) {
          return undefined;
        }
        const decls = st.declarationList.declarations;
        for (const decl of decls) {
          if (!ts.isIdentifier(decl.name) || !decl.initializer) {
            collectBoundPatternNames(decl.name, disallowedRowNames);
            continue;
          }
          if (
            exprReferencesNames(decl.initializer, disallowedRowNames) ||
            exprHasSideEffectOrMutation(decl.initializer)
          ) {
            disallowedRowNames.add(decl.name.text);
            continue;
          }
          const singleStmt = decls.length === 1
            ? st
            : ts.factory.createVariableStatement(
              undefined,
              ts.factory.createVariableDeclarationList(
                [decl],
                ts.NodeFlags.Const,
              ),
            );
          invariantConsts.push({
            name: decl.name.text,
            stmt: singleStmt,
            init: decl.initializer,
          });
        }
      }
    } else {
      retExpr = cb.body;
    }

    if (!retExpr) return undefined;

    const isPrimaryKeySlot0 = (col: ColumnDescriptor): boolean =>
      col.slotId === 0 &&
      localRel.primaryKeyFieldUids.length === 1 &&
      localRel.columns[0]?.fieldUid === localRel.primaryKeyFieldUids[0];

    type ExtractedEq = {
      readonly col: ColumnDescriptor;
      readonly rhs: ts.Expression;
      readonly prefix?: string;
    };

    const extractAtomicEqSide = (
      colSide: ts.Expression,
      rhsSide: ts.Expression,
    ): ExtractedEq | undefined => {
      if (
        isNullLiteralExpr(rhsSide) ||
        exprReferencesNames(rhsSide, disallowedRowNames) ||
        exprHasSideEffectOrMutation(rhsSide)
      ) {
        return undefined;
      }
      const lhs = unwrapExpression(colSide);
      if (
        ts.isPropertyAccessExpression(lhs) &&
        ts.isIdentifier(lhs.expression) &&
        lhs.expression.text === rowIdent
      ) {
        const col = localRel.columns.find((c) => c.name === lhs.name.text);
        if (col && (col.kind === "utf8" || col.kind === "i64")) {
          return { col, rhs: rhsSide };
        }
      }
      if (
        ts.isBinaryExpression(lhs) &&
        lhs.operatorToken.kind === ts.SyntaxKind.PlusToken
      ) {
        const litPrefix = readStringOrConst(lhs.left, constStrings);
        const rightProp = unwrapExpression(lhs.right);
        if (
          litPrefix !== undefined &&
          litPrefix.length > 0 &&
          ts.isPropertyAccessExpression(rightProp) &&
          ts.isIdentifier(rightProp.expression) &&
          rightProp.expression.text === rowIdent
        ) {
          const col = localRel.columns.find(
            (c) => c.name === rightProp.name.text,
          );
          if (col && col.kind === "utf8") {
            return { col, rhs: rhsSide, prefix: litPrefix };
          }
        }
      }
      return undefined;
    };

    const extractSingleAtomicEquality = (
      raw: ts.Expression,
    ): ExtractedEq | undefined => {
      const e = unwrapExpression(raw);
      if (
        !ts.isBinaryExpression(e) ||
        e.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken
      ) {
        return undefined;
      }
      return (
        extractAtomicEqSide(e.left, e.right) ??
          extractAtomicEqSide(e.right, e.left)
      );
    };

    const flattenBinary = (
      raw: ts.Expression,
      opKind: ts.SyntaxKind,
    ): ts.Expression[] => {
      const out: ts.Expression[] = [];
      const visit = (n: ts.Expression): void => {
        const u = unwrapExpression(n);
        if (ts.isBinaryExpression(u) && u.operatorToken.kind === opKind) {
          visit(u.left);
          visit(u.right);
        } else {
          out.push(u);
        }
      };
      visit(raw);
      return out;
    };

    const candidates: {
      readonly disjuncts: readonly ExtractedEq[];
      readonly rank: number;
    }[] = [];

    for (
      const conj of flattenBinary(
        retExpr,
        ts.SyntaxKind.AmpersandAmpersandToken,
      )
    ) {
      const atomic = extractSingleAtomicEquality(conj);
      if (atomic !== undefined) {
        candidates.push({
          disjuncts: [atomic],
          rank: isPrimaryKeySlot0(atomic.col) ? 0 : 1,
        });
        continue;
      }
      const orParts = flattenBinary(conj, ts.SyntaxKind.BarBarToken);
      if (orParts.length >= 2 && orParts.length <= 4) {
        const disjEqs: ExtractedEq[] = [];
        let allValid = true;
        for (const part of orParts) {
          let chosen: ExtractedEq | undefined;
          for (
            const subConj of flattenBinary(
              part,
              ts.SyntaxKind.AmpersandAmpersandToken,
            )
          ) {
            const subEq = extractSingleAtomicEquality(subConj);
            if (subEq !== undefined) {
              if (chosen === undefined || isPrimaryKeySlot0(subEq.col)) {
                chosen = subEq;
              }
            }
          }
          if (chosen === undefined) {
            allValid = false;
            break;
          }
          disjEqs.push(chosen);
        }
        if (allValid && disjEqs.length >= 2 && disjEqs.length <= 4) {
          const hasPk0 = disjEqs.some((d) => isPrimaryKeySlot0(d.col));
          candidates.push({
            disjuncts: disjEqs,
            rank: (hasPk0 ? 2 : 10) + disjEqs.length,
          });
        }
      }
    }

    candidates.sort((a, b) => a.rank - b.rank);

    for (const candidate of candidates) {
      const savedNextFnId = nextFnId;
      const compiledFns: TypedSsaFunction[] = [];
      const specs: {
        readonly slot: SlotId;
        readonly keyFn: string;
        readonly primaryKeyIsSlot0?: boolean;
      }[] = [];
      let candidateOk = true;

      for (const eq of candidate.disjuncts) {
        const neededNames = new Set<string>();
        collectReferencedIdents(eq.rhs, neededNames);
        const neededConstFlags = new Array<boolean>(
          invariantConsts.length,
        ).fill(false);
        for (let i = invariantConsts.length - 1; i >= 0; i--) {
          if (neededNames.has(invariantConsts[i].name)) {
            neededConstFlags[i] = true;
            collectReferencedIdents(invariantConsts[i].init, neededNames);
          }
        }
        const neededStmts: ts.Statement[] = [];
        for (let i = 0; i < invariantConsts.length; i++) {
          if (neededConstFlags[i]) {
            neededStmts.push(invariantConsts[i].stmt);
          }
        }

        const synthFn: FunctionLike = ts.factory.createArrowFunction(
          undefined,
          undefined,
          cb.parameters,
          undefined,
          undefined,
          ts.factory.createBlock(neededStmts, true),
        );

        let hadDiagError = false;
        const expectedRetType = columnKindToSsaType(eq.col.kind);
        const keyFnName = `idx_key_${nextFnId++}`;
        const emitter = new SsaEmitter(
          relationsByName,
          constScalars,
          constStrings,
          localFunctions,
          capColumnSsaTypes,
          (_code, _msg, severity = "error") => {
            if (severity === "error") {
              hadDiagError = true;
            }
          },
        );
        const ssaFn = emitter.lowerFunction(synthFn, keyFnName, "kernel", {
          viewKernelParams: activeView?.params,
          viewEnvIdentName: activeView?.envIdentName,
          viewEnvAliases: activeView?.envAliases,
          omitTupleArgForViewKernel: true,
          trailingReturnExpr: eq.rhs,
          explicitReturnType: expectedRetType,
          ...(eq.prefix !== undefined
            ? { stripReturnedUtf8Prefix: eq.prefix }
            : {}),
        });

        if (
          hadDiagError ||
          emitter.unsupportedReasons.length > 0 ||
          emitter.usedDateNow ||
          ssaFn.declaredWriteRelations.length > 0 ||
          ssaFn.returnType !== expectedRetType ||
          ssaFn.instructions.some((inst) => inst.op === "assert_true") ||
          !verifySsaFunctionReference(ssaFn).ok
        ) {
          candidateOk = false;
          break;
        }
        compiledFns.push(ssaFn);
        const pk0 = isPrimaryKeySlot0(eq.col);
        specs.push({
          slot: eq.col.slotId,
          keyFn: keyFnName,
          ...(pk0 ? { primaryKeyIsSlot0: true } : {}),
        });
      }

      if (candidateOk && specs.length > 0) {
        for (const fn of compiledFns) {
          functions.push(fn);
        }
        return specs;
      }
      nextFnId = savedNextFnId;
    }

    return undefined;
  };

  const inferSortSpec = (
    expr: ts.CallExpression,
    schema: RelationSchema | undefined,
  ): { readonly orderBySlot: SlotId; readonly direction: "asc" | "desc" } => {
    const firstArg = expr.arguments[0];
    if (firstArg) {
      const optsObj = asObjectLiteral(firstArg);
      const colName = optsObj
        ? readStringOrConst(
          findObjectProp(optsObj, "orderBy") ??
            findObjectProp(optsObj, "column"),
          constStrings,
        )
        : readStringOrConst(firstArg, constStrings);
      if (colName) {
        const dirRaw = optsObj
          ? readStringOrConst(
            findObjectProp(optsObj, "direction"),
            constStrings,
          )
          : readStringOrConst(expr.arguments[1], constStrings);
        const dir = dirRaw === "desc" ? "desc" : "asc";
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
      const activeView = activeViewContexts[activeViewContexts.length - 1];
      let indexEqDisjuncts:
        | readonly {
          readonly slot: SlotId;
          readonly keyFn: string;
          readonly primaryKeyIsSlot0?: boolean;
        }[]
        | undefined;
      if (cb) {
        const loweredPred = lowerCallback(cb, fnName, "computed", expr, {
          defaultTupleSchema: upstream.relationSchema,
          viewKernelParams: activeView?.params,
          viewEnvIdentName: activeView?.envIdentName,
          viewEnvAliases: activeView?.envAliases,
          coerceReturnToBool: true,
        });
        if (loweredPred !== undefined) {
          indexEqDisjuncts = tryCompileFilterIndexEqDisjuncts(
            cb,
            upstream,
            activeView,
          );
        }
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
        ...(indexEqDisjuncts !== undefined ? { indexEqDisjuncts } : {}),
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
      const activeView = activeViewContexts[activeViewContexts.length - 1];
      let projectedSchema: RelationSchema | undefined;
      if (cb) {
        const synthRelId = nextSynthRelId++;
        const lowered = lowerCallback(cb, fnName, "computed", expr, {
          defaultTupleSchema: upstream.relationSchema,
          viewKernelParams: activeView?.params,
          viewEnvIdentName: activeView?.envIdentName,
          viewEnvAliases: activeView?.envAliases,
          synthesizeObjectReturn: {
            relationId: synthRelId,
            relationName: `${upstream.relationSchema?.name ?? "map"}_${fnName}`,
            allocFieldUid: () => allocFieldUid(),
            defaultTupleSchema: upstream.relationSchema,
          },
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
        baseRelationId: upstream.baseRelationId ??
          upstream.relationSchema?.relationId,
        relationSchema: effectiveSchema,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (
      method === "innerJoin" ||
      method === "join" ||
      method === "leftJoin"
    ) {
      const isLeftJoin = method === "leftJoin";
      const rightArg = expr.arguments[0];
      let rightMeta = rightArg ? lowerQueryExpr(rightArg, true) : undefined;
      if (!rightMeta) {
        const rightRel = resolveRelationArg(rightArg);
        if (rightRel) {
          rightMeta = ensureScan(rightRel);
        }
      }
      if (!rightMeta) return upstream;

      const secondObj = asObjectLiteral(expr.arguments[1]);
      const fourthObj = asObjectLiteral(expr.arguments[3]);
      const optsExpr = secondObj ?? fourthObj;
      const leftKeyName = secondObj
        ? readStringOrConst(
          findObjectProp(secondObj, "leftKey") ??
            findObjectProp(secondObj, "leftColumn"),
          constStrings,
        )
        : readStringOrConst(expr.arguments[1], constStrings);
      const rightKeyName = secondObj
        ? readStringOrConst(
          findObjectProp(secondObj, "rightKey") ??
            findObjectProp(secondObj, "rightColumn"),
          constStrings,
        )
        : readStringOrConst(expr.arguments[2], constStrings);
      const rightPrefix = optsExpr
        ? readStringOrConst(
          findObjectProp(optsExpr, "rightPrefix"),
          constStrings,
        )
        : undefined;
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
      if (isLeftJoin) {
        const rightColumnDefaults: ScalarValue[] = (
          rightMeta.relationSchema?.columns ?? []
        ).map((col): ScalarValue => {
          if (col.defaultValue !== undefined) {
            if (col.kind === "i64" && typeof col.defaultValue === "number") {
              return BigInt(Math.trunc(col.defaultValue));
            }
            return col.defaultValue;
          }
          if (col.nullable || col.kind === "cap" || col.kind === "null") {
            return null;
          }
          if (col.kind === "i64") return 0n;
          if (col.kind === "f64") return 0;
          if (col.kind === "bool") return false;
          return "";
        });
        operators.push({
          kind: "left_join",
          operatorId,
          leftInputId: upstream.operatorId,
          rightInputId: rightMeta.operatorId,
          leftKeySlot,
          rightKeySlot,
          rightColumnDefaults,
        });
      } else {
        operators.push({
          kind: "inner_join",
          operatorId,
          leftInputId: upstream.operatorId,
          rightInputId: rightMeta.operatorId,
          leftKeySlot,
          rightKeySlot,
        });
      }

      let joinedSchema = upstream.relationSchema;
      if (upstream.relationSchema && rightMeta.relationSchema) {
        const joinRelId = nextSynthRelId++;
        const leftRelId = upstream.relationSchema.relationId;
        const rightRelId = rightMeta.relationSchema.relationId;
        const combinedCols: ColumnDescriptor[] = [];
        const usedNames = new Set<string>();
        for (const lCol of upstream.relationSchema.columns) {
          const newSlotId = combinedCols.length;
          const capType = capColumnSsaTypes.get(`${leftRelId}:${lCol.slotId}`);
          if (capType !== undefined) {
            capColumnSsaTypes.set(`${joinRelId}:${newSlotId}`, capType);
          }
          combinedCols.push({ ...lCol, slotId: newSlotId });
          usedNames.add(lCol.name);
        }
        for (const rCol of rightMeta.relationSchema.columns) {
          const newSlotId = combinedCols.length;
          const capType = capColumnSsaTypes.get(`${rightRelId}:${rCol.slotId}`);
          if (capType !== undefined) {
            capColumnSsaTypes.set(`${joinRelId}:${newSlotId}`, capType);
          }
          const rawName = rightPrefix !== undefined
            ? formatPrefixedName(rightPrefix, rCol.name)
            : rCol.name;
          const colName = usedNames.has(rawName)
            ? `${rightMeta.relationSchema.name}_${rawName}`
            : rawName;
          const nullable = isLeftJoin && rCol.kind === "cap"
            ? true
            : rCol.nullable;
          combinedCols.push({
            ...rCol,
            slotId: newSlotId,
            name: colName,
            nullable,
          });
          usedNames.add(colName);
        }
        joinedSchema = {
          ...upstream.relationSchema,
          relationId: joinRelId,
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
        isBounded: isLeftJoin
          ? upstream.isBounded
          : upstream.isBounded && rightMeta.isBounded,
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
        ? readNumberValue(findObjectProp(optsExpr, "leftCapSlot"), constScalars)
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

      let parsedMeasures: AggregateMeasureSpec[] | undefined;
      const rawMeasuresExpr = optsExpr
        ? findObjectProp(optsExpr, "measures")
        : undefined;
      const unwrappedMeasures = rawMeasuresExpr
        ? unwrapExpression(rawMeasuresExpr)
        : undefined;
      if (
        unwrappedMeasures &&
        ts.isArrayLiteralExpression(unwrappedMeasures)
      ) {
        const specs: AggregateMeasureSpec[] = [];
        for (const el of unwrappedMeasures.elements) {
          const mObj = asObjectLiteral(el);
          if (!mObj) continue;
          const mKind = parseAggregateMeasureKind(
            readStringOrConst(findObjectProp(mObj, "kind"), constStrings),
          );
          const mName = readStringOrConst(
            findObjectProp(mObj, "name"),
            constStrings,
          ) ?? mKind;
          const explicitSlot = readNumberValue(
            findObjectProp(mObj, "valueSlot"),
            constScalars,
          );
          const colName = readStringOrConst(
            findObjectProp(mObj, "valueColumn") ??
              findObjectProp(mObj, "column") ??
              findObjectProp(mObj, "value"),
            constStrings,
          );
          const mValueSlot = explicitSlot ??
            (colName !== undefined
              ? resolveSlotId(upstream.relationSchema, colName)
              : undefined);
          const separator = readStringOrConst(
            findObjectProp(mObj, "separator"),
            constStrings,
          );
          const distinct = readBooleanValue(findObjectProp(mObj, "distinct"));
          specs.push({
            name: mName,
            kind: mKind,
            ...(mValueSlot !== undefined ? { valueSlot: mValueSlot } : {}),
            ...(separator !== undefined ? { separator } : {}),
            ...(distinct !== undefined ? { distinct } : {}),
          });
        }
        if (specs.length > 0) {
          parsedMeasures = specs;
        }
      }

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
        ? readNumberValue(findObjectProp(optsExpr, "valueSlot"), constScalars)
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
        ...(parsedMeasures !== undefined ? { measures: parsedMeasures } : {}),
        rowMode,
      });

      let aggSchema = upstream.relationSchema;
      if (upstream.relationSchema) {
        const aggRelId = nextSynthRelId++;
        const srcRelId = upstream.relationSchema.relationId;
        const aggCols: ColumnDescriptor[] = [];
        const pkUids: FieldUid[] = [];
        for (const gSlot of groupBySlots) {
          const srcCol = upstream.relationSchema.columns[gSlot];
          if (srcCol) {
            const newSlotId = aggCols.length;
            const capType = capColumnSsaTypes.get(`${srcRelId}:${gSlot}`);
            if (capType !== undefined) {
              capColumnSsaTypes.set(`${aggRelId}:${newSlotId}`, capType);
            }
            aggCols.push({ ...srcCol, slotId: newSlotId });
            pkUids.push(srcCol.fieldUid);
          }
        }
        if (parsedMeasures !== undefined) {
          for (const m of parsedMeasures) {
            aggCols.push({
              slotId: aggCols.length,
              fieldUid: allocFieldUid(),
              name: m.name,
              kind: measureKindToColumnKind(m.kind),
              nullable: m.kind.startsWith("min_") || m.kind.startsWith("max_"),
            });
          }
        } else {
          aggCols.push({
            slotId: aggCols.length,
            fieldUid: allocFieldUid(),
            name: aggKind === "count" ? "count" : "sum",
            kind: aggKind === "sum_decimal128" ? "decimal128" : "i64",
            nullable: false,
          });
        }
        aggSchema = {
          ...upstream.relationSchema,
          relationId: aggRelId,
          primaryKeyFieldUids: pkUids.length > 0
            ? pkUids
            : aggCols[0]
            ? [aggCols[0].fieldUid]
            : [],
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
        limitVal = readNumberValue(expr.arguments[0], constScalars) ?? 50;
      } else {
        const startVal = readNumberValue(expr.arguments[0], constScalars) ?? 0;
        const endVal = readNumberValue(expr.arguments[1], constScalars);
        limitVal = endVal !== undefined
          ? Math.max(1, endVal - startVal)
          : Math.max(1, startVal || 50);
      }
      const sort = upstream.pendingSort ?? {
        orderBySlot: 0,
        direction: "asc" as const,
        line: lineOf(expr),
      };
      tryPushDownTopKPastPrimaryKeyLeftJoin(
        upstream.operatorId,
        sort.orderBySlot,
        sort.direction,
        limitVal,
      );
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
        ? (readNumberValue(findObjectProp(optsExpr, "limit"), constScalars) ??
          50)
        : (readNumberValue(expr.arguments[2], constScalars) ?? 50);

      const orderBySlot = resolveSlotId(upstream.relationSchema, colName);
      const direction = dirRaw === "desc" ? "desc" : "asc";
      tryPushDownTopKPastPrimaryKeyLeftJoin(
        upstream.operatorId,
        orderBySlot,
        direction,
        limitVal,
      );
      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "top_k",
        operatorId,
        inputId: upstream.operatorId,
        orderBySlot,
        direction,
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

    const params = parseManifestParams(
      manifestObj ? findObjectProp(manifestObj, "params") : undefined,
    );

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
        ? readNumberValue(findObjectProp(manifestObj, "maxFuel"), constScalars)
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
    const tsProp = manifestObj
      ? findObjectProp(manifestObj, "trustedSurface")
      : undefined;
    if (!isOmittedPolicyExpr(tsProp)) {
      const tsObj = asObjectLiteral(tsProp);
      const surfaceId = tsObj
        ? readStringOrConst(findObjectProp(tsObj, "surfaceId"), constStrings)
        : undefined;
      const actionId = tsObj
        ? readStringOrConst(findObjectProp(tsObj, "actionId"), constStrings)
        : undefined;
      if (surfaceId && actionId) {
        trustedSurface = { surfaceId, actionId };
      } else {
        emitUnresolvedSecurityPolicy("trustedSurface", tsProp!, handlerName);
      }
    }

    const floorProp = manifestObj
      ? findObjectProp(manifestObj, "requiredIntegFloor")
      : undefined;
    const strictFloor = readStrictStringArray(floorProp, constStrings);
    if (!isOmittedPolicyExpr(floorProp) && strictFloor === undefined) {
      emitUnresolvedSecurityPolicy(
        "requiredIntegFloor",
        floorProp!,
        handlerName,
      );
    }
    const requiredIntegFloor = strictFloor && strictFloor.length > 0
      ? strictFloor
      : undefined;

    const reqConfProp = manifestObj
      ? (findObjectProp(manifestObj, "requiredClearanceConfId") ??
        findObjectProp(manifestObj, "declaredConfId"))
      : undefined;
    const requiredClearanceConfId = readNumberValue(reqConfProp, constScalars);
    if (
      !isOmittedPolicyExpr(reqConfProp) &&
      requiredClearanceConfId === undefined
    ) {
      emitUnresolvedSecurityPolicy(
        manifestObj &&
          findObjectProp(manifestObj, "requiredClearanceConfId") !== undefined
          ? "requiredClearanceConfId"
          : "declaredConfId",
        reqConfProp!,
        handlerName,
      );
    }

    let authoredByTupleChecks: HandlerManifest["authoredByTupleChecks"];
    const authoredExpr = manifestObj
      ? findObjectProp(manifestObj, "authoredByTupleChecks")
      : undefined;
    if (!isOmittedPolicyExpr(authoredExpr)) {
      const unwrappedAuth = unwrapExpression(authoredExpr!);
      let authValid = false;
      if (ts.isArrayLiteralExpression(unwrappedAuth)) {
        authValid = true;
        const checks: {
          readonly relationId: RelationId;
          readonly keyParam: string;
        }[] = [];
        for (const el of unwrappedAuth.elements) {
          const chkObj = asObjectLiteral(el);
          if (!chkObj) {
            authValid = false;
            break;
          }
          const relExpr = findObjectProp(chkObj, "relation") ??
            findObjectProp(chkObj, "relationId");
          const relSchema = resolveRelationArg(relExpr);
          const relationId = relSchema?.relationId ??
            readNumberValue(relExpr, constScalars);
          const keyParam = readStringOrConst(
            findObjectProp(chkObj, "keyParam"),
            constStrings,
          );
          if (
            relationId === undefined ||
            keyParam === undefined ||
            keyParam.length === 0
          ) {
            authValid = false;
            break;
          }
          checks.push({ relationId, keyParam });
        }
        if (authValid && checks.length > 0) {
          authoredByTupleChecks = checks;
        }
      }
      if (!authValid) {
        emitUnresolvedSecurityPolicy(
          "authoredByTupleChecks",
          authoredExpr!,
          handlerName,
        );
      }
    }

    const ownerKeyProp = manifestObj
      ? (findObjectProp(manifestObj, "ownerKeyParam") ??
        findObjectProp(manifestObj, "ownerColumn"))
      : undefined;
    const ownerKeyParam = readStringOrConst(ownerKeyProp, constStrings);
    if (!isOmittedPolicyExpr(ownerKeyProp) && ownerKeyParam === undefined) {
      emitUnresolvedSecurityPolicy(
        manifestObj &&
          findObjectProp(manifestObj, "ownerKeyParam") !== undefined
          ? "ownerKeyParam"
          : "ownerColumn",
        ownerKeyProp!,
        handlerName,
      );
    }

    const manifest: HandlerManifest = {
      name: handlerName,
      ssaFunctionName: ssaFn.name,
      params,
      ...(trustedSurface !== undefined ? { trustedSurface } : {}),
      ...(requiredIntegFloor !== undefined ? { requiredIntegFloor } : {}),
      ...(requiredClearanceConfId !== undefined
        ? { requiredClearanceConfId }
        : {}),
      ...(authoredByTupleChecks !== undefined ? { authoredByTupleChecks } : {}),
      ...(ownerKeyParam !== undefined ? { ownerKeyParam } : {}),
    };
    handlers.push(manifest);
    handlerManifestBySymbol.set(handlerName, manifest);
    if (fallbackVarName) {
      handlerManifestBySymbol.set(fallbackVarName, manifest);
    }
    return manifest;
  };

  const resolveFunctionLikeArg = (
    expr: ts.Expression | undefined,
  ): FunctionLike | undefined => {
    if (!expr) return undefined;
    const unwrapped = unwrapExpression(expr);
    if (ts.isArrowFunction(unwrapped) || ts.isFunctionExpression(unwrapped)) {
      return unwrapped;
    }
    if (ts.isIdentifier(unwrapped)) {
      return localFunctions.get(unwrapped.text);
    }
    return undefined;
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

    const argA = hasExplicitName ? call.arguments[1] : call.arguments[0];
    const argB = hasExplicitName ? call.arguments[2] : call.arguments[1];
    const isParameterizedForm = asObjectLiteral(argA) !== undefined &&
      argB !== undefined;

    const specObj = isParameterizedForm
      ? asObjectLiteral(argA)
      : asObjectLiteral(argB);
    const queryOrBuilderArg = isParameterizedForm ? argB : argA;
    if (!queryOrBuilderArg) return undefined;

    const viewParams = parseManifestParams(
      specObj ? findObjectProp(specObj, "params") : undefined,
    );
    const builderFn = resolveFunctionLikeArg(queryOrBuilderArg);

    let envIdentName: string | undefined;
    const envAliases = new Map<string, string>();
    if (builderFn && builderFn.parameters.length > 0) {
      const firstParam = builderFn.parameters[0];
      if (ts.isIdentifier(firstParam.name)) {
        envIdentName = firstParam.name.text;
      } else if (ts.isObjectBindingPattern(firstParam.name)) {
        for (const el of firstParam.name.elements) {
          if (!ts.isIdentifier(el.name)) continue;
          const propName = el.propertyName &&
              (ts.isIdentifier(el.propertyName) ||
                ts.isStringLiteral(el.propertyName))
            ? el.propertyName.text
            : el.name.text;
          envAliases.set(el.name.text, propName);
        }
      }
    }

    insideDefineViewDepth += 1;
    const pushedContext = viewParams.length > 0 || builderFn !== undefined;
    if (pushedContext) {
      activeViewContexts.push({
        params: viewParams,
        ...(envIdentName !== undefined ? { envIdentName } : {}),
        envAliases,
      });
    }

    let queryMeta: OperatorMeta | undefined;
    const savedLocalBindings = new Map<string, OperatorMeta | undefined>();
    try {
      if (builderFn && builderFn.body) {
        if (!ts.isBlock(builderFn.body)) {
          queryMeta = lowerQueryExpr(builderFn.body, true);
        } else {
          for (const stmt of builderFn.body.statements) {
            if (ts.isVariableStatement(stmt)) {
              for (const decl of stmt.declarationList.declarations) {
                if (ts.isIdentifier(decl.name) && decl.initializer) {
                  const localMeta = lowerQueryExpr(decl.initializer, true);
                  if (localMeta) {
                    if (!savedLocalBindings.has(decl.name.text)) {
                      savedLocalBindings.set(
                        decl.name.text,
                        bindingOperators.get(decl.name.text),
                      );
                    }
                    bindingOperators.set(decl.name.text, localMeta);
                  }
                }
              }
            } else if (ts.isReturnStatement(stmt) && stmt.expression) {
              queryMeta = lowerQueryExpr(stmt.expression, true);
              break;
            }
          }
        }
      } else {
        queryMeta = lowerQueryExpr(queryOrBuilderArg, true);
      }
    } finally {
      for (const [k, prev] of savedLocalBindings) {
        if (prev === undefined) {
          bindingOperators.delete(k);
        } else {
          bindingOperators.set(k, prev);
        }
      }
      if (pushedContext) {
        activeViewContexts.pop();
      }
      insideDefineViewDepth -= 1;
    }
    if (!queryMeta) return undefined;
    if (queryMeta.pendingSort !== undefined) {
      addDiagnostic({
        code: "UNBOUNDED_RESULT",
        severity: "cost-opt-in",
        file: options.file,
        line: queryMeta.pendingSort.line,
        message: `Full-table sort in \`${viewName}\` has no \`.limit()\` ` +
          "or `.topK()` bound.",
      });
      const sortOpId = `op_${nextOpId++}`;
      operators.push({
        kind: "top_k",
        operatorId: sortOpId,
        inputId: queryMeta.operatorId,
        orderBySlot: queryMeta.pendingSort.orderBySlot,
        direction: queryMeta.pendingSort.direction,
        limit: 0x7fff_ffff,
      });
      queryMeta = {
        operatorId: sortOpId,
        baseRelationId: queryMeta.baseRelationId,
        relationSchema: queryMeta.relationSchema,
        attachedAspectIds: queryMeta.attachedAspectIds,
        isBounded: false,
      };
      operatorsById.set(sortOpId, queryMeta);
    }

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
      const slotNum = readNumberValue(slotExpr, constScalars);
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

    const viewManifest: ViewManifest = {
      name: viewName,
      rootOperatorId: queryMeta.operatorId,
      baseRelationId,
      outputColumns,
      ...(keyLookupSlot !== undefined ? { keyLookupSlot } : {}),
      ...(viewParams.length > 0 ? { params: viewParams } : {}),
    };
    views.push(viewManifest);
    viewManifestBySymbol.set(viewName, viewManifest);
    if (fallbackVarName) {
      viewManifestBySymbol.set(fallbackVarName, viewManifest);
    }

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
          method === "send" ||
          method === "remove" ||
          method === "delete"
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
        if (callee === "defineConfClass" || callee === "defineWishRelation") {
          return;
        }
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
      if (callee === "defineConfClass" || callee === "defineWishRelation") {
        return;
      }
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
      pendingJsxRoots.push(node);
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
      Math.max(
        1,
        readNumberValue(findObjectProp(configObj, "maxHops"), constScalars) ??
          4,
      ),
    );
    const fuelBudgetPerWindow = readNumberValue(
      findObjectProp(configObj, "fuelBudgetPerWindow"),
      constScalars,
    ) ?? 10_000;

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
      includeUiTree: boolean,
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
        relationsById,
        constStrings,
        constScalars,
        viewManifestBySymbol,
        handlerManifestBySymbol,
      );
      const { manifest, referencedOperators } = lowerer.lower(
        root,
        surfaceId,
        trusted,
        explicitSourceOpId,
        includeUiTree,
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
        emitSurface(trustedNode, true, isRootNode, isRootNode);
      }
      const isRootTrusted = !ts.isJsxFragment(node) &&
        trustedNodes.includes(node);
      if (!isRootTrusted) {
        emitSurface(node, isCfRootTag, true, true);
      }
    } else {
      emitSurface(node, isCfRootTag, true, true);
    }
  };

  lowerStatementsAndBindings(sourceFile);
  for (const jsxRoot of pendingJsxRoots) {
    lowerJsxSubtree(jsxRoot);
  }

  const confClasses = Array.from(confClassesById.values()).sort(
    (a, b) => a.id - b.id,
  );
  const wishBindings = Array.from(wishBindingsByAlias.values());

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
    ...(confClasses.length > 0 ? { confClasses } : {}),
    ...(wishBindings.length > 0 ? { wishBindings } : {}),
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
 * wrappers (`Writable`, `PerSpace`, `Default`, `WriteAuthorizedBy`,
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
      let unsupportedPolicyWrapper: string | undefined;
      let primaryInner: ts.TypeNode | undefined = candidates[0];
      for (const candidate of candidates) {
        const sub = unwrapCfType(candidate, aliases, visited);
        ownerProtected = ownerProtected || sub.ownerProtected;
        isStatement = isStatement || sub.isStatement;
        if (sub.skipPolicy === "audited") skipPolicy = "audited";
        isSessionScoped = isSessionScoped || sub.isSessionScoped;
        isStream = isStream || sub.isStream;
        if (
          unsupportedPolicyWrapper === undefined &&
          sub.unsupportedPolicyWrapper !== undefined
        ) {
          unsupportedPolicyWrapper = sub.unsupportedPolicyWrapper;
        }
        if (candidate === candidates[0]) primaryInner = sub.innerNode;
      }
      return {
        innerNode: primaryInner,
        ownerProtected,
        isStatement,
        skipPolicy,
        isSessionScoped,
        isStream,
        ...(unsupportedPolicyWrapper !== undefined
          ? { unsupportedPolicyWrapper }
          : {}),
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
    if (ASPECT_CTOR_NAMES.has(refName) || refName === "AuditedSkip") {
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
        ...(inner?.unsupportedPolicyWrapper !== undefined
          ? { unsupportedPolicyWrapper: inner.unsupportedPolicyWrapper }
          : {}),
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
        ...(inner?.unsupportedPolicyWrapper !== undefined
          ? { unsupportedPolicyWrapper: inner.unsupportedPolicyWrapper }
          : {}),
      };
    }
    if (CF_UNSUPPORTED_POLICY_WRAPPERS.has(refName)) {
      const inner = typeNode.typeArguments?.[0]
        ? unwrapCfType(typeNode.typeArguments[0], aliases, visited)
        : undefined;
      return {
        innerNode: inner?.innerNode ?? typeNode.typeArguments?.[0],
        ownerProtected: inner?.ownerProtected ?? false,
        isStatement: inner?.isStatement ?? false,
        skipPolicy: inner?.skipPolicy ?? "forbidden",
        isSessionScoped: inner?.isSessionScoped ?? false,
        isStream: inner?.isStream ?? false,
        unsupportedPolicyWrapper: refName,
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
