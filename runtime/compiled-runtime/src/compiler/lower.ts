/**
 * Ahead-of-time TypeScript/JSX pattern compiler producing verified,
 * content-addressed `PlanBundle` artifacts (`GraphIr`, `TypedSSA`,
 * `RelationSchema`, `UiSurfaceManifest`, `RuleManifest`,
 * `LegacyCompartmentNode`, and explicit compile-time diagnostics).
 */

import { basename } from "@std/path";

import { blake3 } from "@noble/hashes/blake3.js";
import { bytesToHex } from "@noble/hashes/utils.js";
import ts from "typescript";

import type {
  AcceptScope,
  ColumnDescriptor,
  ColumnKind,
  CompileDiagnostic,
  ConfClassId,
  ContentDigest,
  FieldUid,
  GraphOperator,
  LegacyCompartmentNode,
  PlanBundle,
  RelationId,
  RelationSchema,
  RowMode,
  RuleManifest,
  SkipPolicy,
  SlotId,
  SsaInstruction,
  SsaValueType,
  TypedSsaFunction,
  UiSurfaceManifest,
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

interface TypeFieldSpec {
  readonly name: string;
  readonly kind: ColumnKind;
  readonly nullable: boolean;
}

interface OperatorMeta {
  readonly operatorId: string;
  readonly relationSchema?: RelationSchema;
  readonly attachedAspectIds: readonly RelationId[];
  readonly isBounded: boolean;
  readonly pendingSort?: {
    readonly orderBySlot: SlotId;
    readonly direction: "asc" | "desc";
    readonly line: number;
  };
}

interface SsaBinding {
  readonly reg: number;
  readonly type: SsaValueType;
  readonly relationSchema?: RelationSchema;
  readonly isSecretOrTuple?: boolean;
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
    if (name === "Uint8Array") return { kind: "bytes", nullable: false };
    if (
      name === "CapabilityRef" ||
      name === "Cap" ||
      name === "Writable" ||
      name === "Cell" ||
      name === "ReadonlyCell"
    ) {
      return { kind: "cap", nullable: false };
    }
    if (name === "i64" || name === "I64" || name === "SeqNo") {
      return { kind: "i64", nullable: false };
    }
    if (name === "Decimal128" || name === "decimal128") {
      return { kind: "decimal128", nullable: false };
    }
    if (name === "CrdtText" || name === "crdtText") {
      return { kind: "crdtText", nullable: false };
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
 * Helper for `compilePatternSource()`, which reads an array of strings from an
 * array literal or single string literal.
 */
function readStringArray(expr: ts.Expression | undefined): string[] {
  if (!expr) return [];
  const unwrapped = unwrapExpression(expr);
  const single = readStringValue(unwrapped);
  if (single !== undefined) return [single];
  if (ts.isArrayLiteralExpression(unwrapped)) {
    const out: string[] = [];
    for (const el of unwrapped.elements) {
      const s = readStringValue(el);
      if (s !== undefined) out.push(s);
    }
    return out;
  }
  return [];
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
  #loopCount = 0;

  /** Constructs an instance for lowering one function body. */
  constructor(relationsByName: ReadonlyMap<string, RelationSchema>) {
    this.#relationsByName = relationsByName;
  }

  //
  // Instance members
  //

  /** Emits a `TypedSsaFunction` from `fn` with the given `name` and `role`. */
  lowerFunction(
    fn: FunctionLike,
    name: string,
    role: "kernel" | "handler",
    defaultTupleSchema?: RelationSchema,
  ): TypedSsaFunction {
    const paramTypes: SsaValueType[] = [];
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
        defaultTupleSchema,
      );
    }

    let retBinding: SsaBinding | undefined;
    if (fn.body) {
      if (ts.isBlock(fn.body)) {
        retBinding = this.#emitBlock(fn.body);
      } else {
        retBinding = this.#emitExpr(fn.body);
      }
    }

    if (!retBinding) {
      const nullReg = this.#allocReg();
      this.#instructions.push({ op: "const_null", dst: nullReg });
      retBinding = { reg: nullReg, type: "null" };
    }

    const last = this.#instructions[this.#instructions.length - 1];
    if (!last || last.op !== "ret") {
      this.#instructions.push({ op: "ret", src: retBinding.reg });
    }

    const maxFuel = Math.min(
      MAX_TURN_FUEL,
      Math.max(16, this.#instructions.length * 4 + this.#loopCount * 256),
    );

    return {
      name,
      role,
      paramTypes,
      returnType: retBinding.type,
      registerCount: this.#nextReg,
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

  #setVar(name: string, binding: SsaBinding): void {
    this.#scopes[this.#scopes.length - 1].set(name, binding);
  }

  #bindParameterPattern(
    pattern: ts.BindingName,
    reg: number,
    type: SsaValueType,
    schema?: RelationSchema,
  ): void {
    if (ts.isIdentifier(pattern)) {
      this.#setVar(pattern.text, {
        reg,
        type,
        relationSchema: schema,
        isSecretOrTuple: schema !== undefined,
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
        const slot = this.#resolveSlot(schema, propName, i);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "tuple_get",
          dst,
          tupleReg: reg,
          slotId: slot.slotId,
          expectedType: slot.ssaType,
        });
        const nestedRel = this.#relationsByName.get(propName);
        if (ts.isIdentifier(el.name)) {
          this.#setVar(el.name.text, {
            reg: dst,
            type: slot.ssaType,
            relationSchema: nestedRel,
            isSecretOrTuple: slot.isSecret,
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
        return {
          slotId: col.slotId,
          ssaType: columnKindToSsaType(col.kind),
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

  #emitStatement(stmt: ts.Statement): SsaBinding | undefined {
    if (ts.isReturnStatement(stmt)) {
      const val = stmt.expression
        ? this.#emitExpr(stmt.expression)
        : this.#emitConstNull();
      this.#instructions.push({ op: "ret", src: val.reg });
      return val;
    }

    if (ts.isVariableStatement(stmt)) {
      for (const decl of stmt.declarationList.declarations) {
        if (ts.isIdentifier(decl.name)) {
          const val = decl.initializer
            ? this.#emitExpr(decl.initializer)
            : this.#emitConstNull();
          this.#setVar(decl.name.text, val);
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
      return undefined;
    }

    if (ts.isExpressionStatement(stmt)) {
      return this.#emitExpr(stmt.expression);
    }

    if (ts.isIfStatement(stmt)) {
      return this.#emitIfStatement(stmt);
    }

    if (
      ts.isForStatement(stmt) ||
      ts.isForOfStatement(stmt) ||
      ts.isWhileStatement(stmt) ||
      ts.isDoStatement(stmt)
    ) {
      this.#loopCount += 1;
      if (ts.isForStatement(stmt) && stmt.initializer) {
        if (ts.isVariableDeclarationList(stmt.initializer)) {
          for (const decl of stmt.initializer.declarations) {
            if (ts.isIdentifier(decl.name) && decl.initializer) {
              this.#setVar(decl.name.text, this.#emitExpr(decl.initializer));
            }
          }
        }
      }
      this.#emitStatement(stmt.statement);
      return undefined;
    }

    if (ts.isBlock(stmt)) {
      return this.#emitBlock(stmt);
    }

    return undefined;
  }

  #emitIfStatement(stmt: ts.IfStatement): SsaBinding | undefined {
    const cond = this.#emitExpr(stmt.expression);
    const usePcPush = Boolean(cond.isSecretOrTuple);
    if (usePcPush) {
      this.#instructions.push({ op: "pc_push", condReg: cond.reg });
    }

    const branchIdx = this.#instructions.length;
    this.#instructions.push({
      op: "branch_if_not",
      condReg: cond.reg,
      targetPc: 0,
    });

    const thenRes = this.#emitStatement(stmt.thenStatement);

    if (stmt.elseStatement) {
      const falseReg = this.#allocReg();
      this.#instructions.push({
        op: "const_bool",
        dst: falseReg,
        value: false,
      });
      const skipElseIdx = this.#instructions.length;
      this.#instructions.push({
        op: "branch_if_not",
        condReg: falseReg,
        targetPc: 0,
      });

      const elseStartPc = this.#instructions.length;
      this.#instructions[branchIdx] = {
        op: "branch_if_not",
        condReg: cond.reg,
        targetPc: elseStartPc,
      };

      this.#emitStatement(stmt.elseStatement);

      const afterPc = this.#instructions.length;
      this.#instructions[skipElseIdx] = {
        op: "branch_if_not",
        condReg: falseReg,
        targetPc: afterPc,
      };
    } else {
      const afterPc = this.#instructions.length;
      this.#instructions[branchIdx] = {
        op: "branch_if_not",
        condReg: cond.reg,
        targetPc: afterPc,
      };
    }

    if (usePcPush) {
      this.#instructions.push({ op: "pc_pop" });
    }

    return thenRes;
  }

  #emitConstNull(): SsaBinding {
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_null", dst });
    return { reg: dst, type: "null" };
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
    if (ts.isTemplateExpression(expr)) {
      return this.#emitTemplateExpr(expr);
    }
    if (ts.isIdentifier(expr)) {
      const bound = this.#lookup(expr.text);
      if (bound) return bound;
      const rel = this.#relationsByName.get(expr.text);
      if (rel) {
        const dst = this.#allocReg();
        this.#instructions.push({ op: "const_utf8", dst, value: rel.name });
        return { reg: dst, type: "utf8", relationSchema: rel };
      }
      return this.#emitConstNull();
    }
    if (ts.isPropertyAccessExpression(expr)) {
      return this.#emitPropertyAccess(expr);
    }
    if (ts.isPrefixUnaryExpression(expr)) {
      return this.#emitPrefixUnary(expr);
    }
    if (ts.isBinaryExpression(expr)) {
      return this.#emitBinary(expr);
    }
    if (ts.isConditionalExpression(expr)) {
      const cond = this.#emitExpr(expr.condition);
      const whenTrue = this.#emitExpr(expr.whenTrue);
      const whenFalse = this.#emitExpr(expr.whenFalse);
      const dst = this.#allocReg();
      this.#instructions.push({
        op: "select",
        dst,
        condReg: cond.reg,
        whenTrueReg: whenTrue.reg,
        whenFalseReg: whenFalse.reg,
      });
      return {
        reg: dst,
        type: whenTrue.type,
        isSecretOrTuple: cond.isSecretOrTuple ||
          whenTrue.isSecretOrTuple ||
          whenFalse.isSecretOrTuple,
      };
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

  #emitTemplateExpr(expr: ts.TemplateExpression): SsaBinding {
    let accReg = this.#allocReg();
    this.#instructions.push({
      op: "const_utf8",
      dst: accReg,
      value: expr.head.text,
    });
    let isSecret = false;
    for (const span of expr.templateSpans) {
      const val = this.#emitExpr(span.expression);
      isSecret = isSecret || Boolean(val.isSecretOrTuple);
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
    if (propName === "length" && obj.type === "utf8") {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "str_len_utf16", dst, src: obj.reg });
      return { reg: dst, type: "i64", isSecretOrTuple: obj.isSecretOrTuple };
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
      isSecretOrTuple: Boolean(obj.isSecretOrTuple) || slot.isSecret ||
        obj.type === "tuple",
    };
  }

  #emitPrefixUnary(expr: ts.PrefixUnaryExpression): SsaBinding {
    const operand = this.#emitExpr(expr.operand);
    if (expr.operator === ts.SyntaxKind.ExclamationToken) {
      const dst = this.#allocReg();
      this.#instructions.push({ op: "not_bool", dst, src: operand.reg });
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
      this.#instructions.push({ op: "const_f64", dst: zeroReg, value: 0 });
      this.#instructions.push({
        op: "sub_f64",
        dst,
        lhs: zeroReg,
        rhs: operand.reg,
      });
      return {
        reg: dst,
        type: "f64",
        isSecretOrTuple: operand.isSecretOrTuple,
      };
    }
    return operand;
  }

  #emitBinary(expr: ts.BinaryExpression): SsaBinding {
    const op = expr.operatorToken.kind;
    if (op === ts.SyntaxKind.EqualsToken && ts.isIdentifier(expr.left)) {
      const rhs = this.#emitExpr(expr.right);
      this.#setVar(expr.left.text, rhs);
      return rhs;
    }

    const lhs = this.#emitExpr(expr.left);
    const rhs = this.#emitExpr(expr.right);
    const secret = Boolean(lhs.isSecretOrTuple || rhs.isSecretOrTuple);
    const dst = this.#allocReg();

    if (op === ts.SyntaxKind.PlusToken) {
      if (lhs.type === "utf8" || rhs.type === "utf8") {
        this.#instructions.push({
          op: "str_concat",
          dst,
          lhs: lhs.reg,
          rhs: rhs.reg,
        });
        return { reg: dst, type: "utf8", isSecretOrTuple: secret };
      }
      const isInt = lhs.type === "i64" && rhs.type === "i64";
      this.#instructions.push({
        op: isInt ? "add_i64" : "add_f64",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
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
      const opCode = op === ts.SyntaxKind.MinusToken
        ? (isInt ? "sub_i64" : "sub_f64")
        : op === ts.SyntaxKind.AsteriskToken
        ? (isInt ? "mul_i64" : "mul_f64")
        : (isInt ? "div_i64" : "div_f64");
      this.#instructions.push({ op: opCode, dst, lhs: lhs.reg, rhs: rhs.reg });
      return {
        reg: dst,
        type: isInt ? "i64" : "f64",
        isSecretOrTuple: secret,
      };
    }

    if (
      op === ts.SyntaxKind.EqualsEqualsEqualsToken ||
      op === ts.SyntaxKind.EqualsEqualsToken
    ) {
      const isCap = lhs.type.startsWith("cap_") && rhs.type.startsWith("cap_");
      this.#instructions.push({
        op: isCap ? "cap_eq" : "eq",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }

    if (
      op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsToken
    ) {
      const eqReg = this.#allocReg();
      const isCap = lhs.type.startsWith("cap_") && rhs.type.startsWith("cap_");
      this.#instructions.push({
        op: isCap ? "cap_eq" : "eq",
        dst: eqReg,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      this.#instructions.push({ op: "not_bool", dst, src: eqReg });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }

    if (op === ts.SyntaxKind.LessThanToken) {
      this.#instructions.push({
        op: "lt_i64",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }
    if (op === ts.SyntaxKind.LessThanEqualsToken) {
      this.#instructions.push({
        op: "le_i64",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }
    if (op === ts.SyntaxKind.GreaterThanToken) {
      this.#instructions.push({
        op: "lt_i64",
        dst,
        lhs: rhs.reg,
        rhs: lhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }
    if (op === ts.SyntaxKind.GreaterThanEqualsToken) {
      this.#instructions.push({
        op: "le_i64",
        dst,
        lhs: rhs.reg,
        rhs: lhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }
    if (op === ts.SyntaxKind.AmpersandAmpersandToken) {
      this.#instructions.push({
        op: "and_bool",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      return { reg: dst, type: "bool", isSecretOrTuple: secret };
    }
    if (
      op === ts.SyntaxKind.BarBarToken ||
      op === ts.SyntaxKind.QuestionQuestionToken
    ) {
      this.#instructions.push({
        op: "or_bool",
        dst,
        lhs: lhs.reg,
        rhs: rhs.reg,
      });
      return { reg: dst, type: lhs.type, isSecretOrTuple: secret };
    }

    return lhs;
  }

  #emitCall(expr: ts.CallExpression): SsaBinding {
    if (ts.isIdentifier(expr.expression)) {
      const fnName = expr.expression.text;
      if (fnName === "allocateSeq" || fnName === "nextSeq") {
        const key = readStringValue(expr.arguments[0]) ?? "default";
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "allocate_seq",
          dst,
          counterKey: key,
        });
        return { reg: dst, type: "i64" };
      }
      if (fnName === "seededRand") {
        const tag = readStringValue(expr.arguments[0]) ?? "default";
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "seeded_rand_u64",
          dst,
          domainTag: tag,
        });
        return { reg: dst, type: "i64" };
      }
      if (fnName === "capEq" && expr.arguments.length >= 2) {
        const lhs = this.#emitExpr(expr.arguments[0]);
        const rhs = this.#emitExpr(expr.arguments[1]);
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "cap_eq",
          dst,
          lhs: lhs.reg,
          rhs: rhs.reg,
        });
        return { reg: dst, type: "bool" };
      }
      if (fnName === "capNarrow" && expr.arguments.length >= 2) {
        const src = this.#emitExpr(expr.arguments[0]);
        const target = readStringValue(expr.arguments[1]) === "compare"
          ? "compare"
          : "read";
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
        };
      }
      if (fnName === "regexExtract" && expr.arguments.length >= 2) {
        const src = this.#emitExpr(expr.arguments[0]);
        const pattern = readStringValue(expr.arguments[1]) ?? ".*";
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_extract",
          dst,
          src: src.reg,
          pattern,
        });
        return { reg: dst, type: "utf8", isSecretOrTuple: src.isSecretOrTuple };
      }
      if (fnName === "stageOutbox" && expr.arguments.length >= 4) {
        const sinkName = readStringValue(expr.arguments[0]) ?? "https";
        const dest = this.#emitExpr(expr.arguments[1]);
        const payload = this.#emitExpr(expr.arguments[2]);
        const idem = this.#emitExpr(expr.arguments[3]);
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
    }

    if (ts.isPropertyAccessExpression(expr.expression)) {
      const method = expr.expression.name.text;
      const recvExpr = unwrapExpression(expr.expression.expression);

      if (ts.isIdentifier(recvExpr)) {
        const rel = this.#relationsByName.get(recvExpr.text);
        if (rel) {
          return this.#emitRelationCall(rel, method, expr.arguments);
        }
      }

      const recv = this.#emitExpr(recvExpr);
      if (method === "slice" && recv.type === "utf8") {
        const start = expr.arguments[0]
          ? this.#emitExpr(expr.arguments[0])
          : this.#emitConstZeroI64();
        const end = expr.arguments[1]
          ? this.#emitExpr(expr.arguments[1])
          : this.#emitConstZeroI64();
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "str_slice_utf16",
          dst,
          src: recv.reg,
          start: start.reg,
          end: end.reg,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: recv.isSecretOrTuple,
        };
      }
      if (method === "match" && recv.type === "utf8" && expr.arguments[0]) {
        const pat = ts.isRegularExpressionLiteral(expr.arguments[0])
          ? expr.arguments[0].text
          : (readStringValue(expr.arguments[0]) ?? ".*");
        const dst = this.#allocReg();
        this.#instructions.push({
          op: "regex_extract",
          dst,
          src: recv.reg,
          pattern: pat,
        });
        return {
          reg: dst,
          type: "utf8",
          isSecretOrTuple: recv.isSecretOrTuple,
        };
      }
      if (
        (method === "set" || method === "push" || method === "update") &&
        expr.arguments.length >= 1
      ) {
        const targetRel = recv.relationSchema ??
          this.#relationsByName.values().next().value;
        if (targetRel) {
          return this.#emitRelationCall(targetRel, method, expr.arguments);
        }
      }
    }

    return this.#emitConstNull();
  }

  #emitConstZeroI64(): SsaBinding {
    const dst = this.#allocReg();
    this.#instructions.push({ op: "const_i64", dst, value: 0n });
    return { reg: dst, type: "i64" };
  }

  #emitRelationCall(
    rel: RelationSchema,
    method: string,
    args: ts.NodeArray<ts.Expression>,
  ): SsaBinding {
    if (method === "get" || method === "read") {
      this.#readRelations.add(rel.relationId);
      const key = args[0] ? this.#emitExpr(args[0]) : this.#emitConstNull();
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
      };
    }

    if (
      method === "insert" ||
      method === "set" ||
      method === "put" ||
      method === "upsert" ||
      method === "update" ||
      method === "push"
    ) {
      this.#writeRelations.add(rel.relationId);
      const hasExplicitKey = args.length >= 2 &&
        !ts.isObjectLiteralExpression(unwrapExpression(args[0]));
      const key = hasExplicitKey
        ? this.#emitExpr(args[0])
        : this.#emitPayloadKey(rel, args[0]);
      const payloadExpr = hasExplicitKey ? args[1] : args[0];
      const slotValues: { readonly slotId: SlotId; readonly reg: number }[] =
        [];

      if (payloadExpr) {
        const unwrapped = unwrapExpression(payloadExpr);
        if (ts.isObjectLiteralExpression(unwrapped)) {
          for (const prop of unwrapped.properties) {
            if (ts.isPropertyAssignment(prop) && ts.isIdentifier(prop.name)) {
              const propName = prop.name.text;
              const col = rel.columns.find((c) => c.name === propName);
              const val = this.#emitExpr(prop.initializer);
              slotValues.push({
                slotId: col ? col.slotId : slotValues.length,
                reg: val.reg,
              });
            } else if (ts.isShorthandPropertyAssignment(prop)) {
              const col = rel.columns.find((c) => c.name === prop.name.text);
              const val = this.#emitExpr(prop.name);
              slotValues.push({
                slotId: col ? col.slotId : slotValues.length,
                reg: val.reg,
              });
            }
          }
        } else {
          const val = this.#emitExpr(unwrapped);
          slotValues.push({ slotId: 0, reg: val.reg });
        }
      }

      this.#instructions.push({
        op: "write_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        slotValues,
        targetMaxConfId: rel.sharedPartitionMaxExistenceConfId,
      });
      return key;
    }

    if (method === "delete" || method === "remove") {
      this.#writeRelations.add(rel.relationId);
      const key = args[0] ? this.#emitExpr(args[0]) : this.#emitConstNull();
      this.#instructions.push({
        op: "delete_tuple",
        relationId: rel.relationId,
        keyReg: key.reg,
        targetMaxConfId: rel.sharedPartitionMaxExistenceConfId,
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
        if (pkExpr) return this.#emitExpr(pkExpr);
      }
    }
    return this.#emitConstZeroI64();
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
    const safeTag = tagName === "TrustedSurface" ? "div" : tagName;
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
  const typeSpecs = collectTypeSpecs(sourceFile);

  const relations: RelationSchema[] = [];
  const relationsByName = new Map<string, RelationSchema>();
  const relationsById = new Map<RelationId, RelationSchema>();
  const operators: GraphOperator[] = [];
  const operatorsById = new Map<string, OperatorMeta>();
  const bindingOperators = new Map<string, OperatorMeta>();
  const functions: TypedSsaFunction[] = [];
  const functionNames = new Map<string, string>();
  const surfaces: UiSurfaceManifest[] = [];
  const rules: RuleManifest[] = [];
  const legacyNodes: LegacyCompartmentNode[] = [];
  const diagnostics: CompileDiagnostic[] = [];

  let nextRelationId = 1;
  let nextFieldUid = 1;
  let nextOpId = 1;
  let nextFnId = 1;
  let nextLegacyId = 1;
  let nextSurfaceId = 1;
  let nextRuleId = 1;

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
    const explicitName = readStringValue(firstArg);
    const configObj = asObjectLiteral(secondArg) ?? asObjectLiteral(firstArg);

    const name = explicitName ??
      (configObj
        ? readStringValue(findObjectProp(configObj, "name"))
        : undefined) ??
      symbolName ??
      `rel_${nextRelationId}`;

    const skipPolicyRaw = configObj
      ? readStringValue(findObjectProp(configObj, "skipPolicy"))
      : undefined;
    const skipPolicy: SkipPolicy = skipPolicyRaw === "audited"
      ? "audited"
      : "forbidden";

    const maxExistenceConf: ConfClassId = (configObj
      ? readNumberValue(
        findObjectProp(configObj, "sharedPartitionMaxExistenceConfId"),
      )
      : undefined) ?? 0;

    const announcedAcrossSpaces =
      (configObj
        ? readBooleanValue(findObjectProp(configObj, "announcedAcrossSpaces"))
        : undefined) ?? false;

    const writeAuthorizedPrincipals = configObj
      ? readStringArray(findObjectProp(configObj, "writeAuthorizedPrincipals"))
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
          let declaredConfId: ConfClassId | undefined;
          let requiredIntegFloor: readonly string[] | undefined;

          if (ts.isStringLiteral(init)) {
            kind = parseColumnKind(init.text);
          } else if (ts.isObjectLiteralExpression(init)) {
            kind = parseColumnKind(
              readStringValue(findObjectProp(init, "kind")),
            );
            nullable = readBooleanValue(findObjectProp(init, "nullable")) ??
              false;
            declaredConfId = readNumberValue(
              findObjectProp(init, "declaredConfId"),
            );
            const floor = readStringArray(
              findObjectProp(init, "requiredIntegFloor"),
            );
            if (floor.length > 0) requiredIntegFloor = floor;
          }

          columns.push({
            slotId: columns.length,
            fieldUid: nextFieldUid++,
            name: colName,
            kind,
            nullable,
            ...(declaredConfId !== undefined ? { declaredConfId } : {}),
            ...(requiredIntegFloor !== undefined ? { requiredIntegFloor } : {}),
          });
        }
      }
    }

    if (typeArgs && typeArgs.length > 0) {
      const fields = resolveTypeFields(typeArgs[0], typeSpecs);
      for (const f of fields) {
        if (seenColNames.has(f.name)) continue;
        seenColNames.add(f.name);
        columns.push({
          slotId: columns.length,
          fieldUid: nextFieldUid++,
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

    const schema: RelationSchema = {
      relationId: nextRelationId++,
      descriptorId: 1,
      name,
      tableKind,
      primaryKeyFieldUids,
      columns,
      skipPolicy,
      sharedPartitionMaxExistenceConfId: maxExistenceConf,
      announcedAcrossSpaces,
      writeAuthorizedPrincipals,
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
    defaultTupleSchema?: RelationSchema,
  ): TypedSsaFunction | undefined => {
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
      emitLegacy(fn, verdict.reason ?? "legacy-js", callNode, kind);
      return undefined;
    }
    const role = kind === "handler" || kind === "action" ? "handler" : "kernel";
    const ssaFn = new SsaEmitter(relationsByName).lowerFunction(
      fn,
      name,
      role,
      defaultTupleSchema,
    );
    functions.push(ssaFn);
    return ssaFn;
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
    const name = readStringValue(unwrapped);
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
   * `.orderBy`, `.limit`, `.distinct`), returning its `OperatorMeta` when
   * `expr` represents a query.
   */
  const lowerQueryExpr = (
    rawExpr: ts.Expression,
  ): OperatorMeta | undefined => {
    const expr = unwrapExpression(rawExpr);

    if (ts.isIdentifier(expr)) {
      return bindingOperators.get(expr.text);
    }

    if (!ts.isCallExpression(expr)) return undefined;

    if (ts.isIdentifier(expr.expression)) {
      const fnName = expr.expression.text;
      if (fnName === "scan") {
        const schema = resolveRelationArg(expr.arguments[0]);
        if (!schema) return undefined;
        const operatorId = `op_${nextOpId++}`;
        operators.push({
          kind: "scan",
          operatorId,
          relationId: schema.relationId,
        });
        const meta: OperatorMeta = {
          operatorId,
          relationSchema: schema,
          attachedAspectIds: [],
          isBounded: false,
        };
        operatorsById.set(operatorId, meta);
        return meta;
      }
      return undefined;
    }

    if (!ts.isPropertyAccessExpression(expr.expression)) return undefined;
    const method = expr.expression.name.text;
    const recv = expr.expression.expression;

    if (method === "scan" && ts.isIdentifier(recv)) {
      const schema = relationsByName.get(recv.text);
      if (!schema) return undefined;
      const operatorId = `op_${nextOpId++}`;
      operators.push({
        kind: "scan",
        operatorId,
        relationId: schema.relationId,
      });
      const meta: OperatorMeta = {
        operatorId,
        relationSchema: schema,
        attachedAspectIds: [],
        isBounded: false,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    const upstream = lowerQueryExpr(recv);
    if (!upstream) return undefined;

    if (method === "filter") {
      const cb = extractCallback(expr, localFunctions);
      const fnName = `pred_${nextFnId++}`;
      if (cb) {
        lowerCallback(cb, fnName, "computed", expr, upstream.relationSchema);
        const optsExpr = asObjectLiteral(expr.arguments[1]);
        const hasIndexHint = optsExpr !== undefined &&
          (findObjectProp(optsExpr, "indexHint") !== undefined ||
            findObjectProp(optsExpr, "useIndex") !== undefined);

        if (!hasIndexHint && upstream.relationSchema) {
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
      if (cb) {
        lowerCallback(cb, fnName, "computed", expr, upstream.relationSchema);
      }
      const operatorId = `op_${nextOpId++}`;
      const preservedSlots = upstream.relationSchema?.columns.map((c) =>
        c.slotId
      );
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
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "innerJoin") {
      const rightArg = expr.arguments[0];
      let rightMeta = rightArg ? lowerQueryExpr(rightArg) : undefined;
      if (!rightMeta) {
        const rightRel = resolveRelationArg(rightArg);
        if (rightRel) {
          const scanId = `op_${nextOpId++}`;
          operators.push({
            kind: "scan",
            operatorId: scanId,
            relationId: rightRel.relationId,
          });
          rightMeta = {
            operatorId: scanId,
            relationSchema: rightRel,
            attachedAspectIds: [],
            isBounded: false,
          };
          operatorsById.set(scanId, rightMeta);
        }
      }
      if (!rightMeta) return upstream;

      const optsExpr = asObjectLiteral(expr.arguments[1]);
      const leftKeyName = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "leftKey"))
        : readStringValue(expr.arguments[1]);
      const rightKeyName = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "rightKey"))
        : readStringValue(expr.arguments[2]);
      const hasIndexHint = optsExpr !== undefined &&
        (findObjectProp(optsExpr, "indexHint") !== undefined ||
          findObjectProp(optsExpr, "useIndex") !== undefined);

      const leftKeySlot = resolveSlotId(upstream.relationSchema, leftKeyName);
      const rightKeySlot = resolveSlotId(
        rightMeta.relationSchema,
        rightKeyName,
      );

      if (!hasIndexHint) {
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
      const meta: OperatorMeta = {
        operatorId,
        relationSchema: upstream.relationSchema,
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
      const cardinality =
        readStringValue(findObjectProp(optsExpr, "cardinality")) === "many"
          ? "many"
          : "one";
      const acceptScopeRaw = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "acceptScope"))
        : undefined;
      const acceptScope: AcceptScope = acceptScopeRaw === "spaceOwner" ||
          acceptScopeRaw === "anySpaceMember" ||
          acceptScopeRaw === "namedPrincipals"
        ? acceptScopeRaw
        : "currentUser";
      const rowMode: RowMode = optsExpr &&
          readStringValue(findObjectProp(optsExpr, "rowMode")) === "cleared"
        ? "cleared"
        : "fail";
      const capColName = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "leftCap"))
        : undefined;
      const leftCapSlot = resolveSlotId(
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
        ? readStringValue(findObjectProp(optsExpr, "rowMode"))
        : undefined;
      const rowMode: RowMode = method === "clearedAggregate" ||
          method === "clearedCount" ||
          explicitRowMode === "cleared"
        ? "cleared"
        : "fail";

      checkClearedPolicy(upstream, rowMode, expr);

      const groupByNames = optsExpr
        ? readStringArray(findObjectProp(optsExpr, "groupBy"))
        : [];
      const groupBySlots = groupByNames.map((name) =>
        resolveSlotId(upstream.relationSchema, name)
      );
      const opName = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "op"))
        : undefined;
      const aggKind: "count" | "sum_i64" | "sum_decimal128" =
        method === "sum" || opName === "sum_i64"
          ? "sum_i64"
          : opName === "sum_decimal128"
          ? "sum_decimal128"
          : "count";
      const valColName = method === "sum"
        ? readStringValue(expr.arguments[0])
        : (optsExpr
          ? readStringValue(findObjectProp(optsExpr, "value"))
          : undefined);
      const valueSlot = valColName !== undefined
        ? resolveSlotId(upstream.relationSchema, valColName)
        : undefined;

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
      const meta: OperatorMeta = {
        operatorId,
        relationSchema: upstream.relationSchema,
        attachedAspectIds: upstream.attachedAspectIds,
        isBounded: true,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "orderBy" || method === "sort") {
      const colName = readStringValue(expr.arguments[0]);
      const dir = readStringValue(expr.arguments[1]) === "desc"
        ? "desc"
        : "asc";
      return {
        ...upstream,
        pendingSort: {
          orderBySlot: resolveSlotId(upstream.relationSchema, colName),
          direction: dir,
          line: lineOf(expr),
        },
      };
    }

    if (method === "limit") {
      const limitVal = readNumberValue(expr.arguments[0]) ?? 50;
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
        ? readStringValue(findObjectProp(optsExpr, "orderBy"))
        : readStringValue(expr.arguments[0]);
      const dirRaw = optsExpr
        ? readStringValue(findObjectProp(optsExpr, "direction"))
        : readStringValue(expr.arguments[1]);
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
        relationSchema: upstream.relationSchema,
        attachedAspectIds: upstream.attachedAspectIds,
        isBounded: true,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    if (method === "distinct") {
      const keyNames = readStringArray(expr.arguments[0]);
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
      const meta: OperatorMeta = {
        ...upstream,
        operatorId,
      };
      operatorsById.set(operatorId, meta);
      return meta;
    }

    return undefined;
  };

  const lowerStatementsAndBindings = (node: ts.Node): void => {
    if (
      ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) &&
      node.initializer
    ) {
      const varName = node.name.text;
      const init = unwrapExpression(node.initializer);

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
        if (callee === "computed" || callee === "lift" || callee === "derive") {
          const cb = extractCallback(init, localFunctions);
          if (cb) {
            const bodyExpr = !ts.isBlock(cb.body!) ? cb.body : undefined;
            const innerQuery = bodyExpr ? lowerQueryExpr(bodyExpr) : undefined;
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
            const ssaFn = lowerCallback(
              cb,
              varName,
              callee as CallbackKind,
              init,
              relations[0],
            );
            if (ssaFn) {
              functionNames.set(varName, ssaFn.name);
            }
          }
          return;
        }
        if (callee === "handler" || callee === "action") {
          const cb = extractCallback(init, localFunctions);
          if (cb) {
            const ssaFn = lowerCallback(
              cb,
              varName,
              callee as CallbackKind,
              init,
            );
            if (ssaFn) {
              functionNames.set(varName, ssaFn.name);
            }
          }
          return;
        }
      }
    }

    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const callee = node.expression.text;
      if (callee === "Rule" || callee === "defineRule") {
        lowerRuleCall(node);
        return;
      }
      if (callee === "pattern") {
        const cb = extractCallback(node, localFunctions);
        if (cb) {
          const verdict = classifyCallback(cb, "pattern");
          if (verdict.classification === "reactive-write-refactor") {
            addDiagnostic({
              code: "REACTIVE_WRITE_FORBIDDEN",
              severity: "error",
              file: options.file,
              line: lineOf(node),
              message: `Pattern body performs reactive write (${
                verdict.reason ?? "reactive-write"
              }).`,
            });
          } else if (verdict.classification === "legacy-compartment") {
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
        const ssaFn = lowerCallback(unwrapped, handlerFn, "handler", call);
        if (ssaFn) handlerFn = ssaFn.name;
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
    const findTrusted = (cur: ts.Node): void => {
      if (
        (ts.isJsxElement(cur) &&
          cur.openingElement.tagName.getText(sourceFile) ===
            "TrustedSurface") ||
        (ts.isJsxSelfClosingElement(cur) &&
          cur.tagName.getText(sourceFile) === "TrustedSurface")
      ) {
        trustedNodes.push(cur);
        return;
      }
      ts.forEachChild(cur, findTrusted);
    };
    findTrusted(node);

    const emitSurface = (
      root: ts.JsxElement | ts.JsxSelfClosingElement | ts.JsxFragment,
      trusted: boolean,
    ): void => {
      let explicitSourceOpId = "";
      let explicitSurfaceId = "";
      if (!ts.isJsxFragment(root)) {
        const attrs = ts.isJsxElement(root)
          ? root.openingElement.attributes
          : root.attributes;
        for (const attr of attrs.properties) {
          if (!ts.isJsxAttribute(attr) || !attr.initializer) continue;
          const attrName = attr.name.getText(sourceFile);
          if (
            (attrName === "id" || attrName === "surfaceId") &&
            ts.isStringLiteral(attr.initializer)
          ) {
            explicitSurfaceId = attr.initializer.text;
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

      const surfaceId = explicitSurfaceId || `surface_${nextSurfaceId++}`;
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
      surfaces.push(manifest);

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

    if (trustedNodes.length > 0) {
      for (const trustedNode of trustedNodes) {
        emitSurface(trustedNode, true);
      }
      const isRootTrusted = !ts.isJsxFragment(node) &&
        trustedNodes.includes(node);
      if (!isRootTrusted) {
        emitSurface(node, false);
      }
    } else {
      emitSurface(node, false);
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
 * Helper for `compilePatternSource()`, which collects `interface` and object
 * `type` declarations in `sourceFile` for schema field inference.
 */
function collectTypeSpecs(
  sourceFile: ts.SourceFile,
): Map<string, readonly TypeFieldSpec[]> {
  const specs = new Map<string, readonly TypeFieldSpec[]>();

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
        });
      }
    }
    return fields;
  };

  const visit = (node: ts.Node): void => {
    if (ts.isInterfaceDeclaration(node)) {
      specs.set(node.name.text, extractMembers(node.members));
    } else if (
      ts.isTypeAliasDeclaration(node) &&
      ts.isTypeLiteralNode(node.type)
    ) {
      specs.set(node.name.text, extractMembers(node.type.members));
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return specs;
}

/**
 * Helper for `compilePatternSource()`, which resolves a type argument node into
 * concrete column field specs.
 */
function resolveTypeFields(
  typeNode: ts.TypeNode,
  typeSpecs: ReadonlyMap<string, readonly TypeFieldSpec[]>,
): readonly TypeFieldSpec[] {
  if (ts.isTypeReferenceNode(typeNode)) {
    return typeSpecs.get(typeNode.typeName.getText()) ?? [];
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
        });
      }
    }
    return fields;
  }
  return [];
}
