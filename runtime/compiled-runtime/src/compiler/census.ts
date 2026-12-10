/**
 * Automated AST lowering census across the Common Fabric pattern corpus.
 *
 * Scans `.ts` and `.tsx` pattern modules under `patterns/` to measure how many
 * reactive callbacks (`computed`, `lift`, `derive`) and handlers (`handler`,
 * `action`) lower directly to `GraphIr` + `TypedSSA`, require reactive-write
 * refactoring, or fall back to a SES `LegacyCompartmentNode`.
 */

import { join, relative } from "@std/path";

import ts from "typescript";

import type {
  PatternCallbackCensusEntry,
  PatternCensusReport,
} from "../types.ts";
import { compilePatternSource } from "./lower.ts";

/** Pattern directories included in the repository lowering census. */
const PATTERN_CATEGORIES = [
  "system",
  "product",
  "apps",
  "examples",
  "showcase",
] as const;

/** Function names representing reactive callbacks in patterns. */
const REACTIVE_CALL_NAMES = new Set(["computed", "lift", "derive"]);

/** Function names representing event handlers or actions in patterns. */
const HANDLER_CALL_NAMES = new Set(["handler", "action"]);

/** Mutating methods indicative of cell, relation, or stream writes. */
const MUTATION_METHODS = new Set([
  "set",
  "push",
  "update",
  "send",
  "remove",
  "delete",
]);

/** Array-producing method names used to identify local JS arrays. */
const ARRAY_METHOD_NAMES = new Set([
  "concat",
  "entries",
  "filter",
  "flat",
  "flatMap",
  "from",
  "keys",
  "map",
  "slice",
  "split",
  "values",
]);

/** Assignment operators checked for local `let` reassignment detection. */
const ASSIGNMENT_OPERATORS = new Set([
  ts.SyntaxKind.EqualsToken,
  ts.SyntaxKind.PlusEqualsToken,
  ts.SyntaxKind.MinusEqualsToken,
  ts.SyntaxKind.AsteriskEqualsToken,
  ts.SyntaxKind.SlashEqualsToken,
  ts.SyntaxKind.PercentEqualsToken,
  ts.SyntaxKind.AmpersandAmpersandEqualsToken,
  ts.SyntaxKind.BarBarEqualsToken,
  ts.SyntaxKind.QuestionQuestionEqualsToken,
]);

/** Callback construct kind recognized by the pattern analyzer. */
export type CallbackKind = PatternCallbackCensusEntry["kind"];

/** Verdict classification produced by `classifyCallback()`. */
export type Classification = PatternCallbackCensusEntry["classification"];

/** Supported function AST node shapes for pattern callbacks. */
export type FunctionLike =
  | ts.ArrowFunction
  | ts.FunctionExpression
  | ts.FunctionDeclaration;

/** Classification outcome returned by `classifyCallback()`. */
export interface ClassificationResult {
  /** Lowering classification verdict. */
  readonly classification: Classification;
  /** Specific syntactic blocker or control-flow reason when applicable. */
  readonly reason?: string;
  /** Whether the callback contains local loops, `try..catch`, or `let` writes. */
  readonly hasLoopOrLet: boolean;
}

interface LocalBindings {
  readonly arrays: ReadonlySet<string>;
  readonly maps: ReadonlySet<string>;
  readonly sets: ReadonlySet<string>;
  readonly lets: ReadonlySet<string>;
}

/** Reactive handle type names that wrap mutable state in callback signatures. */
const REACTIVE_HANDLE_TYPE_PATTERN = /\b(Writable|Cell|Stream|OpaqueRef)\b/;

function isReactiveHandleTypeNode(typeNode: ts.TypeNode | undefined): boolean {
  if (!typeNode) return false;
  return REACTIVE_HANDLE_TYPE_PATTERN.test(typeNode.getText());
}

/**
 * Collects plain non-Cell parameter identifiers from `params`. When
 * `includeUntyped` is `false` (top-level `pattern(...)` callbacks), only
 * parameters carrying an explicit non-Cell type annotation are treated as plain
 * local values.
 */
function collectNonCellParams(
  params: readonly ts.ParameterDeclaration[],
  includeUntyped: boolean,
): Set<string> {
  const nonCells = new Set<string>();
  for (const param of params) {
    if (ts.isIdentifier(param.name)) {
      if (param.type !== undefined) {
        if (!isReactiveHandleTypeNode(param.type)) {
          nonCells.add(param.name.text);
        }
      } else if (includeUntyped) {
        nonCells.add(param.name.text);
      }
    } else if (ts.isObjectBindingPattern(param.name)) {
      const propTypes = new Map<string, ts.TypeNode>();
      if (param.type && ts.isTypeLiteralNode(param.type)) {
        for (const member of param.type.members) {
          if (ts.isPropertySignature(member) && member.type) {
            const key = member.name.getText();
            propTypes.set(key, member.type);
          }
        }
      }
      for (const elem of param.name.elements) {
        if (!ts.isIdentifier(elem.name)) continue;
        const propKey = elem.propertyName && ts.isIdentifier(elem.propertyName)
          ? elem.propertyName.text
          : elem.name.text;
        const propType = propTypes.get(propKey);
        if (propType !== undefined) {
          if (!isReactiveHandleTypeNode(propType)) {
            nonCells.add(elem.name.text);
          }
        } else if (param.type !== undefined) {
          if (!isReactiveHandleTypeNode(param.type)) {
            nonCells.add(elem.name.text);
          }
        } else if (includeUntyped) {
          nonCells.add(elem.name.text);
        }
      }
    } else if (ts.isArrayBindingPattern(param.name)) {
      const allow = param.type !== undefined
        ? !isReactiveHandleTypeNode(param.type)
        : includeUntyped;
      if (allow) {
        for (const elem of param.name.elements) {
          if (ts.isBindingElement(elem) && ts.isIdentifier(elem.name)) {
            nonCells.add(elem.name.text);
          }
        }
      }
    }
  }
  return nonCells;
}

/**
 * Collects named local functions declared in `sourceFile` so identifier-passed
 * callbacks resolve during static analysis.
 */
export function collectLocalFunctions(
  sourceFile: ts.SourceFile,
): Map<string, FunctionLike> {
  const map = new Map<string, FunctionLike>();
  const visit = (node: ts.Node): void => {
    if (ts.isFunctionDeclaration(node) && node.name && node.body) {
      map.set(node.name.text, node);
    } else if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.initializer &&
      (ts.isArrowFunction(node.initializer) ||
        ts.isFunctionExpression(node.initializer))
    ) {
      map.set(node.name.text, node.initializer);
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
  return map;
}

/**
 * Strips type assertions and parentheses around an expression.
 */
export function unwrapExpression(expr: ts.Expression): ts.Expression {
  let current = expr;
  while (
    ts.isParenthesizedExpression(current) ||
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isTypeAssertionExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

/**
 * Extracts the callback function node passed to a pattern primitive call.
 */
export function extractCallback(
  call: ts.CallExpression,
  localFunctions: ReadonlyMap<string, FunctionLike>,
): FunctionLike | undefined {
  for (let i = call.arguments.length - 1; i >= 0; i--) {
    const unwrapped = unwrapExpression(call.arguments[i]);
    if (ts.isArrowFunction(unwrapped) || ts.isFunctionExpression(unwrapped)) {
      return unwrapped;
    }
  }
  if (call.arguments.length > 0) {
    const last = unwrapExpression(call.arguments[call.arguments.length - 1]);
    if (ts.isIdentifier(last)) {
      return localFunctions.get(last.text);
    }
  }
  return undefined;
}

/**
 * Helper for `collectLocalBindings()`, which checks if a variable declaration
 * initializes a plain local JavaScript array rather than a reactive cell.
 */
function isLocalArrayDeclaration(decl: ts.VariableDeclaration): boolean {
  if (decl.type) {
    const typeText = decl.type.getText();
    if (
      !typeText.includes("Writable") &&
      !typeText.includes("Cell") &&
      (ts.isArrayTypeNode(decl.type) || typeText.startsWith("Array<") ||
        typeText.startsWith("readonly "))
    ) {
      return true;
    }
  }
  if (!decl.initializer) return false;
  const init = unwrapExpression(decl.initializer);
  if (ts.isArrayLiteralExpression(init)) return true;
  if (
    ts.isNewExpression(init) &&
    ts.isIdentifier(init.expression) &&
    init.expression.text === "Array"
  ) {
    return true;
  }
  if (
    ts.isBinaryExpression(init) &&
    (init.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken ||
      init.operatorToken.kind === ts.SyntaxKind.BarBarToken)
  ) {
    return ts.isArrayLiteralExpression(unwrapExpression(init.right));
  }
  if (
    ts.isCallExpression(init) && ts.isPropertyAccessExpression(init.expression)
  ) {
    return ARRAY_METHOD_NAMES.has(init.expression.name.text);
  }
  return false;
}

/**
 * Helper for `collectLocalBindings()`, which checks if a variable declaration
 * initializes a local `Map` or `WeakMap`.
 */
function isLocalMapDeclaration(decl: ts.VariableDeclaration): boolean {
  if (decl.type) {
    const typeText = decl.type.getText();
    if (
      (typeText.startsWith("Map<") || typeText.startsWith("WeakMap<")) &&
      !typeText.includes("Writable") &&
      !typeText.includes("Cell")
    ) {
      return true;
    }
  }
  if (!decl.initializer) return false;
  const init = unwrapExpression(decl.initializer);
  return (
    ts.isNewExpression(init) &&
    ts.isIdentifier(init.expression) &&
    (init.expression.text === "Map" || init.expression.text === "WeakMap")
  );
}

/**
 * Helper for `collectLocalBindings()`, which checks if a variable declaration
 * initializes a local `Set` or `WeakSet`.
 */
function isLocalSetDeclaration(decl: ts.VariableDeclaration): boolean {
  if (decl.type) {
    const typeText = decl.type.getText();
    if (
      (typeText.startsWith("Set<") || typeText.startsWith("WeakSet<")) &&
      !typeText.includes("Writable") &&
      !typeText.includes("Cell")
    ) {
      return true;
    }
  }
  if (!decl.initializer) return false;
  const init = unwrapExpression(decl.initializer);
  return (
    ts.isNewExpression(init) &&
    ts.isIdentifier(init.expression) &&
    (init.expression.text === "Set" || init.expression.text === "WeakSet")
  );
}

/**
 * Helper for `classifyCallback()`, which returns true when a call node opens a
 * nested reactive or handler primitive that has its own census entry.
 */
function isPatternPrimitiveCall(node: ts.Node): boolean {
  if (!ts.isCallExpression(node) || !ts.isIdentifier(node.expression)) {
    return false;
  }
  const name = node.expression.text;
  return (
    REACTIVE_CALL_NAMES.has(name) ||
    HANDLER_CALL_NAMES.has(name) ||
    name === "defineHandler" ||
    name === "defineView" ||
    name === "defineRule" ||
    name === "Rule" ||
    name === "pattern"
  );
}

/**
 * Helper for `classifyCallback()`, which returns true when a node is a JSX
 * event-handler attribute (`onClick`, `oncf-send`, `on-change`) whose inline
 * callback runs imperatively on user interaction rather than reactively.
 */
function isJsxEventHandlerAttribute(node: ts.Node): boolean {
  if (!ts.isJsxAttribute(node)) return false;
  const name = node.name.getText();
  return /^on([A-Z]|cf-|-)/.test(name);
}

/**
 * Helper for `classifyCallback()`, which gathers local `let` variables, plain
 * arrays, and local maps declared directly inside `root`.
 */
function collectLocalBindings(root: ts.Node): LocalBindings {
  const arrays = new Set<string>();
  const maps = new Set<string>();
  const sets = new Set<string>();
  const lets = new Set<string>();

  const visit = (node: ts.Node): void => {
    if (node !== root && isPatternPrimitiveCall(node)) return;
    if (isJsxEventHandlerAttribute(node)) return;
    if (ts.isVariableDeclarationList(node)) {
      const isLet = (node.flags & ts.NodeFlags.Let) !== 0;
      for (const decl of node.declarations) {
        if (!ts.isIdentifier(decl.name)) continue;
        const name = decl.name.text;
        if (isLet) lets.add(name);
        if (isLocalArrayDeclaration(decl)) arrays.add(name);
        if (isLocalMapDeclaration(decl)) maps.add(name);
        if (isLocalSetDeclaration(decl)) sets.add(name);
      }
    }
    ts.forEachChild(node, visit);
  };

  visit(root);
  return { arrays, maps, sets, lets };
}

/**
 * Helper for `detectLegacyReason()`, which checks whether `expr` names `name`
 * directly or on `globalThis` / `window`.
 */
function matchesGlobalName(expr: ts.Expression, name: string): boolean {
  if (ts.isIdentifier(expr)) return expr.text === name;
  if (ts.isPropertyAccessExpression(expr) && ts.isIdentifier(expr.expression)) {
    const obj = expr.expression.text;
    return (
      (obj === "globalThis" || obj === "window") && expr.name.text === name
    );
  }
  return false;
}

/**
 * Helper for `classifyCallback()`, which detects excluded dynamic or
 * non-deterministic JS constructs requiring a `LegacyCompartmentNode`.
 *
 * `Date.now()` lowers deterministically to `event.timeSec * 1000` in imperative
 * handlers (`isReactive === false`), while reactive views remain side-effect
 * and wall-clock free (`reason: "date-now"`).
 */
function detectLegacyReason(
  node: ts.Node,
  isReactive: boolean,
): string | undefined {
  if (ts.isAwaitExpression(node)) return "async-await";
  if (ts.isForOfStatement(node) && node.awaitModifier !== undefined) {
    return "async-await";
  }
  if (
    (ts.isArrowFunction(node) ||
      ts.isFunctionExpression(node) ||
      ts.isFunctionDeclaration(node) ||
      ts.isMethodDeclaration(node)) &&
    node.modifiers?.some((m) => m.kind === ts.SyntaxKind.AsyncKeyword)
  ) {
    return "async-await";
  }

  if (ts.isCallExpression(node)) {
    const callee = node.expression;
    if (callee.kind === ts.SyntaxKind.ImportKeyword) return "dynamic-import";
    if (matchesGlobalName(callee, "eval")) return "eval-or-function";
    if (matchesGlobalName(callee, "Function")) return "eval-or-function";
    if (
      matchesGlobalName(callee, "setTimeout") ||
      matchesGlobalName(callee, "setInterval")
    ) {
      return "timer";
    }
    if (
      ts.isPropertyAccessExpression(callee) &&
      ts.isIdentifier(callee.expression)
    ) {
      const obj = callee.expression.text;
      const prop = callee.name.text;
      if (obj === "Date" && prop === "now" && isReactive) return "date-now";
      if (obj === "Math" && prop === "random") return "math-random";
      if (obj === "Object" && prop === "setPrototypeOf") {
        return "prototype-mutation";
      }
    }
  }

  if (ts.isNewExpression(node)) {
    if (matchesGlobalName(node.expression, "Function")) {
      return "eval-or-function";
    }
    if (matchesGlobalName(node.expression, "Proxy")) return "proxy";
    if (matchesGlobalName(node.expression, "Promise")) return "new-promise";
  }

  if (
    ts.isPropertyAccessExpression(node) &&
    node.name.text === "__proto__"
  ) {
    return "prototype-mutation";
  }
  if (
    ts.isElementAccessExpression(node) &&
    ts.isStringLiteral(node.argumentExpression) &&
    node.argumentExpression.text === "__proto__"
  ) {
    return "prototype-mutation";
  }
  if (
    ts.isPropertyAssignment(node) &&
    ((ts.isIdentifier(node.name) && node.name.text === "__proto__") ||
      (ts.isStringLiteral(node.name) && node.name.text === "__proto__"))
  ) {
    return "prototype-mutation";
  }

  if (
    (ts.isClassDeclaration(node) || ts.isClassExpression(node)) &&
    node.heritageClauses?.some((h) => h.token === ts.SyntaxKind.ExtendsKeyword)
  ) {
    return "class-extends";
  }

  return undefined;
}

/**
 * Helper for `classifyCallback()`, which detects reactive state mutations
 * (`.set`, `.push`, `.update`, `.send`, `.remove`, `.delete`, `.key(...).set`)
 * against cells, relations, or streams.
 */
function detectReactiveWriteReason(
  node: ts.Node,
  bindings: LocalBindings,
  nonCellParamScopes: readonly ReadonlySet<string>[],
): string | undefined {
  if (
    !ts.isCallExpression(node) ||
    !ts.isPropertyAccessExpression(node.expression)
  ) {
    return undefined;
  }
  const method = node.expression.name.text;
  if (!MUTATION_METHODS.has(method)) return undefined;

  const receiver = unwrapExpression(node.expression.expression);
  if (ts.isIdentifier(receiver)) {
    for (let i = nonCellParamScopes.length - 1; i >= 0; i--) {
      if (nonCellParamScopes[i].has(receiver.text)) {
        return undefined;
      }
    }
    if (method === "push" && bindings.arrays.has(receiver.text)) {
      return undefined;
    }
    if (
      (method === "set" || method === "delete") &&
      bindings.maps.has(receiver.text)
    ) {
      return undefined;
    }
    if (method === "delete" && bindings.sets.has(receiver.text)) {
      return undefined;
    }
  }

  if (method === "send") return "stream-send-in-reactive";
  if (method === "push") return "cell-push-in-reactive";
  if (method === "update") return "cell-update-in-reactive";
  if (method === "remove") return "cell-remove-in-reactive";
  if (method === "delete") return "cell-delete-in-reactive";
  return "cell-set-in-reactive";
}

/**
 * Helper for `classifyCallback()`, which detects local control-flow loops,
 * `try..catch` blocks, or `let` reassignments lowerable to fuel-metered SSA.
 */
function detectSsaControlReason(
  node: ts.Node,
  bindings: LocalBindings,
): string | undefined {
  if (
    ts.isForStatement(node) ||
    ts.isForOfStatement(node) ||
    ts.isForInStatement(node) ||
    ts.isWhileStatement(node) ||
    ts.isDoStatement(node)
  ) {
    return "local-loop";
  }
  if (ts.isTryStatement(node)) return "try-catch";

  if (
    ts.isBinaryExpression(node) &&
    ASSIGNMENT_OPERATORS.has(node.operatorToken.kind) &&
    ts.isIdentifier(node.left) &&
    bindings.lets.has(node.left.text)
  ) {
    return "local-let-reassignment";
  }

  if (
    (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) &&
    (node.operator === ts.SyntaxKind.PlusPlusToken ||
      node.operator === ts.SyntaxKind.MinusMinusToken) &&
    ts.isIdentifier(node.operand) &&
    bindings.lets.has(node.operand.text)
  ) {
    return "local-let-reassignment";
  }

  return undefined;
}

/**
 * Collects identifier callees invoked directly inside `root` (excluding calls
 * nested inside inner pattern primitives or JSX event attributes).
 */
function collectDirectIdentifierCalls(root: ts.Node): Set<string> {
  const called = new Set<string>();
  const visit = (node: ts.Node): void => {
    if (node !== root && isPatternPrimitiveCall(node)) return;
    if (isJsxEventHandlerAttribute(node)) return;
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      !isPatternPrimitiveCall(node)
    ) {
      called.add(node.expression.text);
    }
    ts.forEachChild(node, visit);
  };
  visit(root);
  return called;
}

/**
 * Shared AST walker classifying `root` under reactive or imperative rules.
 */
function classifyAstRoot(
  root: ts.Node,
  isReactive: boolean,
  initialNonCellParams: ReadonlySet<string>,
  skipUninvokedHelperDecls = false,
): ClassificationResult {
  const bindings = collectLocalBindings(root);
  const directCalls = skipUninvokedHelperDecls
    ? collectDirectIdentifierCalls(root)
    : undefined;
  const paramScopes: ReadonlySet<string>[] = [initialNonCellParams];
  let legacyReason: string | undefined;
  let reactiveWriteReason: string | undefined;
  let ssaControlReason: string | undefined;

  const visit = (node: ts.Node): void => {
    if (legacyReason !== undefined) return;
    if (node !== root && isPatternPrimitiveCall(node)) return;
    if (isReactive && isJsxEventHandlerAttribute(node)) return;
    if (directCalls !== undefined && node !== root) {
      if (
        ts.isFunctionDeclaration(node) &&
        node.name !== undefined &&
        !directCalls.has(node.name.text)
      ) {
        return;
      }
      if (
        ts.isVariableDeclaration(node) &&
        ts.isIdentifier(node.name) &&
        node.initializer !== undefined
      ) {
        const init = unwrapExpression(node.initializer);
        if (
          (ts.isArrowFunction(init) || ts.isFunctionExpression(init)) &&
          !directCalls.has(node.name.text)
        ) {
          return;
        }
      }
    }

    legacyReason = detectLegacyReason(node, isReactive);
    if (legacyReason !== undefined) return;

    const pushedParamScope = node !== root &&
      (ts.isArrowFunction(node) ||
        ts.isFunctionExpression(node) ||
        ts.isFunctionDeclaration(node));
    if (pushedParamScope) {
      paramScopes.push(collectNonCellParams(node.parameters, true));
    }

    if (isReactive && reactiveWriteReason === undefined) {
      reactiveWriteReason = detectReactiveWriteReason(
        node,
        bindings,
        paramScopes,
      );
    }
    if (ssaControlReason === undefined) {
      ssaControlReason = detectSsaControlReason(node, bindings);
    }

    ts.forEachChild(node, visit);
    if (pushedParamScope) {
      paramScopes.pop();
    }
  };

  visit(root);

  if (legacyReason !== undefined) {
    return {
      classification: "legacy-compartment",
      reason: legacyReason,
      hasLoopOrLet: ssaControlReason !== undefined,
    };
  }
  if (reactiveWriteReason !== undefined) {
    return {
      classification: "reactive-write-refactor",
      reason: reactiveWriteReason,
      hasLoopOrLet: ssaControlReason !== undefined,
    };
  }
  if (ssaControlReason !== undefined) {
    return {
      classification: "pure-local-loop-ssa",
      reason: ssaControlReason,
      hasLoopOrLet: true,
    };
  }
  return { classification: "direct-lowered", hasLoopOrLet: false };
}

/**
 * Classifies one callback AST node into its lowering category and reason.
 */
export function classifyCallback(
  fn: FunctionLike,
  kind: CallbackKind,
): ClassificationResult {
  const body = fn.body;
  if (!body) {
    return { classification: "direct-lowered", hasLoopOrLet: false };
  }

  const isReactive = kind === "computed" ||
    kind === "lift" ||
    kind === "derive" ||
    kind === "pattern";

  if (fn.modifiers?.some((m) => m.kind === ts.SyntaxKind.AsyncKeyword)) {
    return {
      classification: "legacy-compartment",
      reason: "async-await",
      hasLoopOrLet: false,
    };
  }

  const outerNonCells = collectNonCellParams(
    fn.parameters,
    kind !== "pattern",
  );
  return classifyAstRoot(
    body,
    isReactive,
    outerNonCells,
    kind === "pattern",
  );
}

/**
 * Helper for `analyzePatternSource()`, which counts nested reactive/handler
 * callbacks inside a `pattern(...)` callback body.
 */
function hasNestedCallbacks(fn: FunctionLike): boolean {
  if (!fn.body) return false;
  let found = false;
  const visit = (node: ts.Node): void => {
    if (found) return;
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const name = node.expression.text;
      if (
        REACTIVE_CALL_NAMES.has(name) ||
        HANDLER_CALL_NAMES.has(name) ||
        name === "defineHandler" ||
        name === "defineView"
      ) {
        found = true;
        return;
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(fn.body);
  return found;
}

/** Collects hoisted `function name() {}` declarations directly in `statements`. */
function collectHoistedFunctionsInBlock(
  statements: readonly ts.Statement[],
): Map<string, FunctionLike> {
  const frame = new Map<string, FunctionLike>();
  for (const stmt of statements) {
    if (ts.isFunctionDeclaration(stmt) && stmt.name && stmt.body) {
      frame.set(stmt.name.text, stmt);
    }
  }
  return frame;
}

/** Read-only view resolving function bindings from innermost to outermost scope. */
function createLexicalFunctionLookup(
  scopes: readonly Map<string, FunctionLike>[],
): ReadonlyMap<string, FunctionLike> {
  return {
    get(name: string): FunctionLike | undefined {
      for (let i = scopes.length - 1; i >= 0; i--) {
        const hit = scopes[i].get(name);
        if (hit !== undefined) return hit;
      }
      return undefined;
    },
    has(name: string): boolean {
      return this.get(name) !== undefined;
    },
    get size(): number {
      let total = 0;
      for (const frame of scopes) total += frame.size;
      return total;
    },
    entries(): MapIterator<[string, FunctionLike]> {
      return new Map<string, FunctionLike>().entries();
    },
    keys(): MapIterator<string> {
      return new Map<string, FunctionLike>().keys();
    },
    values(): MapIterator<FunctionLike> {
      return new Map<string, FunctionLike>().values();
    },
    forEach(): void {},
    [Symbol.iterator](): MapIterator<[string, FunctionLike]> {
      return new Map<string, FunctionLike>()[Symbol.iterator]();
    },
  };
}

/**
 * Analyzes a single pattern source string and returns census entries for every
 * reactive callback (`computed`, `lift`, `derive`, `defineView`),
 * handler/action (`handler`, `action`, `defineHandler`), and relevant
 * top-level `pattern(...)` body.
 */
/**
 * Internal file analysis helper returning both per-callback census entries
 * (annotated with compiler-backed `compilerClean`) and whether the full file
 * compiled with zero error diagnostics and zero `LegacyCompartmentNode`s.
 */
function analyzePatternSourceInternal(
  file: string,
  category: string,
  sourceText: string,
): {
  readonly entries: readonly PatternCallbackCensusEntry[];
  readonly fileCompilerClean: boolean;
} {
  const bundle = compilePatternSource({ file, sourceText });
  const errorLines = new Set<number>();
  let hasAnyError = false;
  for (const diag of bundle.diagnostics) {
    if (diag.severity === "error") {
      hasAnyError = true;
      errorLines.add(diag.line);
    }
  }
  const legacyLines = new Set<number>();
  for (const leg of bundle.legacyNodes) {
    const colonIdx = leg.sourceLocation.lastIndexOf(":");
    if (colonIdx !== -1) {
      const parsed = Number(leg.sourceLocation.slice(colonIdx + 1));
      if (Number.isInteger(parsed)) {
        legacyLines.add(parsed);
      }
    }
  }
  const fileCompilerClean = !hasAnyError && bundle.legacyNodes.length === 0;

  const scriptKind = file.endsWith(".tsx")
    ? ts.ScriptKind.TSX
    : ts.ScriptKind.TS;
  const sourceFile = ts.createSourceFile(
    file,
    sourceText,
    ts.ScriptTarget.Latest,
    true,
    scriptKind,
  );
  const scopes: Map<string, FunctionLike>[] = [
    collectHoistedFunctionsInBlock(sourceFile.statements),
  ];
  const lexicalFunctions = createLexicalFunctionLookup(scopes);
  const entries: PatternCallbackCensusEntry[] = [];

  const pushEntry = (
    node: ts.CallExpression,
    kind: CallbackKind,
    result: ClassificationResult,
  ): void => {
    const pos = sourceFile.getLineAndCharacterOfPosition(
      node.getStart(sourceFile),
    );
    const line = pos.line + 1;
    const syntacticallyLowered = result.classification === "direct-lowered" ||
      result.classification === "pure-local-loop-ssa";
    const compilerClean = syntacticallyLowered &&
      !errorLines.has(line) &&
      !legacyLines.has(line);
    entries.push({
      file,
      category,
      kind,
      line,
      classification: result.classification,
      ...(result.reason !== undefined ? { reason: result.reason } : {}),
      compilerClean,
    });
  };

  const visit = (node: ts.Node): void => {
    if (ts.isBlock(node)) {
      scopes.push(collectHoistedFunctionsInBlock(node.statements));
      ts.forEachChild(node, visit);
      scopes.pop();
      return;
    }

    if (
      ts.isFunctionExpression(node) &&
      node.name !== undefined
    ) {
      const selfFrame = new Map<string, FunctionLike>([[node.name.text, node]]);
      scopes.push(selfFrame);
      ts.forEachChild(node, visit);
      scopes.pop();
      return;
    }

    if (ts.isVariableDeclaration(node)) {
      if (node.initializer) {
        visit(node.initializer);
        const unwrappedInit = unwrapExpression(node.initializer);
        if (
          ts.isIdentifier(node.name) &&
          (ts.isArrowFunction(unwrappedInit) ||
            ts.isFunctionExpression(unwrappedInit))
        ) {
          scopes[scopes.length - 1].set(node.name.text, unwrappedInit);
        }
      }
      return;
    }

    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
      const name = node.expression.text;
      if (
        REACTIVE_CALL_NAMES.has(name) ||
        HANDLER_CALL_NAMES.has(name) ||
        name === "pattern"
      ) {
        const cb = extractCallback(node, lexicalFunctions);
        if (cb) {
          const kind = name as CallbackKind;
          const result = classifyCallback(cb, kind);
          const includePatternEntry = kind !== "pattern" ||
            result.classification !== "direct-lowered" ||
            !hasNestedCallbacks(cb);
          if (includePatternEntry) {
            pushEntry(node, kind, result);
          }
        }
      } else if (name === "defineHandler") {
        const cb = extractCallback(node, lexicalFunctions);
        if (cb) {
          pushEntry(node, "handler", classifyCallback(cb, "handler"));
        }
      } else if (name === "defineView") {
        const cb = extractCallback(node, lexicalFunctions);
        if (cb) {
          pushEntry(node, "computed", classifyCallback(cb, "computed"));
        } else if (node.arguments.length >= 2) {
          const queryExpr = node.arguments[1];
          pushEntry(
            node,
            "computed",
            classifyAstRoot(queryExpr, true, new Set()),
          );
        }
      }
    }
    ts.forEachChild(node, visit);
  };

  ts.forEachChild(sourceFile, visit);
  return { entries, fileCompilerClean };
}

/**
 * Analyzes a single pattern source string and returns census entries for every
 * reactive callback (`computed`, `lift`, `derive`, `defineView`),
 * handler/action (`handler`, `action`, `defineHandler`), and relevant
 * top-level `pattern(...)` body, backed by `compilePatternSource()`.
 */
export function analyzePatternSource(
  file: string,
  category: string,
  sourceText: string,
): readonly PatternCallbackCensusEntry[] {
  return analyzePatternSourceInternal(file, category, sourceText).entries;
}

/**
 * Helper for `collectPatternFiles()`, which returns true when a repository-
 * relative path should be skipped by the corpus census.
 */
function shouldSkipPatternFile(relPath: string): boolean {
  const normalized = relPath.replaceAll("\\", "/");
  if (!normalized.endsWith(".ts") && !normalized.endsWith(".tsx")) return true;
  if (normalized.endsWith(".d.ts")) return true;
  if (normalized.endsWith(".test.ts") || normalized.endsWith(".test.tsx")) {
    return true;
  }
  if (/(^|\/)tools(\/|$)/.test(normalized)) return true;
  if (
    /(^|\/)iframe-[^/]+\//.test(normalized) &&
    /(^|\/)(guest\.tsx?|contract\.ts)$/.test(normalized)
  ) {
    return true;
  }
  return false;
}

/**
 * Helper for `runPatternCorpusCensus()`, which recursively gathers sorted
 * pattern source files inside a category directory.
 */
function collectPatternFiles(
  repoRoot: string,
  categoryDir: string,
): readonly string[] {
  const files: string[] = [];
  const walkDir = (dir: string): void => {
    let dirEntries: Iterable<Deno.DirEntry>;
    try {
      dirEntries = Deno.readDirSync(dir);
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return;
      throw error;
    }
    const sorted = Array.from(dirEntries).sort((a, b) =>
      a.name.localeCompare(b.name)
    );
    for (const entry of sorted) {
      const fullPath = join(dir, entry.name);
      if (entry.isDirectory) {
        if (entry.name === "node_modules" || entry.name === "dist") continue;
        walkDir(fullPath);
      } else if (entry.isFile) {
        const rel = relative(repoRoot, fullPath).replaceAll("\\", "/");
        if (!shouldSkipPatternFile(rel)) {
          files.push(fullPath);
        }
      }
    }
  };
  walkDir(categoryDir);
  return files;
}

/**
 * Runs the automated lowering census over `patterns/system`,
 * `patterns/product`, `patterns/apps`, `patterns/examples`, and
 * `patterns/showcase` under `repoRoot`.
 */
export function runPatternCorpusCensus(repoRoot: string): PatternCensusReport {
  const entries: PatternCallbackCensusEntry[] = [];
  let filesScanned = 0;
  let compilerCleanFileCount = 0;

  for (const category of PATTERN_CATEGORIES) {
    const categoryDir = join(repoRoot, "patterns", category);
    const files = collectPatternFiles(repoRoot, categoryDir);
    for (const fullPath of files) {
      filesScanned += 1;
      const rel = relative(repoRoot, fullPath).replaceAll("\\", "/");
      const sourceText = Deno.readTextFileSync(fullPath);
      const analyzed = analyzePatternSourceInternal(rel, category, sourceText);
      if (analyzed.fileCompilerClean) {
        compilerCleanFileCount += 1;
      }
      for (const entry of analyzed.entries) {
        entries.push(entry);
      }
    }
  }

  let reactiveCallbacksTotal = 0;
  let handlersTotal = 0;
  let loweredDirectlyCount = 0;
  let compilerCleanCallbackCount = 0;
  let reactiveWriteCount = 0;
  let legacyCompartmentCount = 0;
  const reasonCounts = new Map<string, number>();

  for (const entry of entries) {
    if (
      entry.kind === "computed" ||
      entry.kind === "lift" ||
      entry.kind === "derive"
    ) {
      reactiveCallbacksTotal += 1;
    } else if (entry.kind === "handler" || entry.kind === "action") {
      handlersTotal += 1;
    }

    if (
      entry.classification === "direct-lowered" ||
      entry.classification === "pure-local-loop-ssa"
    ) {
      loweredDirectlyCount += 1;
    } else if (entry.classification === "reactive-write-refactor") {
      reactiveWriteCount += 1;
    } else if (entry.classification === "legacy-compartment") {
      legacyCompartmentCount += 1;
    }
    if (entry.compilerClean === true) {
      compilerCleanCallbackCount += 1;
    }

    if (entry.reason !== undefined) {
      reasonCounts.set(entry.reason, (reasonCounts.get(entry.reason) ?? 0) + 1);
    }
  }

  const totalEntries = entries.length;
  const loweredPercentage = totalEntries === 0
    ? 0
    : Number(((loweredDirectlyCount / totalEntries) * 100).toFixed(2));

  const sortedReasons = Array.from(reasonCounts.entries()).sort((a, b) =>
    b[1] - a[1] || a[0].localeCompare(b[0])
  );
  const reasonsBreakdown: Record<string, number> = {};
  for (const [reason, count] of sortedReasons) {
    reasonsBreakdown[reason] = count;
  }

  return {
    filesScanned,
    reactiveCallbacksTotal,
    handlersTotal,
    loweredDirectlyCount,
    loweredPercentage,
    compilerCleanFileCount,
    compilerCleanCallbackCount,
    reactiveWriteCount,
    legacyCompartmentCount,
    reasonsBreakdown,
    entries,
  };
}
