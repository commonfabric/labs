/** Checks writes and context reads through authored function bodies. */

import ts from "typescript";

import type { Report } from "./diagnostic.ts";
import type { SchemaChecks } from "./schema.ts";
import {
  type Body,
  bodyOf,
  constInitializer,
  containingBody,
  forEachReturnExpression,
  isAssignment,
  isBody,
  memberKey,
  resolveValue,
  symbolAt,
  type Symbols,
  unalias,
  unwrap,
  walk,
  writtenTarget,
} from "./symbols.ts";

interface Origin {
  readonly kind: "state" | "event" | "context" | "module";
  readonly path: readonly string[];
  readonly passed?: ReadonlySet<string>;
  readonly declaration?: ts.VariableDeclaration;
}

interface Argument {
  readonly expression: ts.Expression;
  readonly frame: Frame;
  readonly path: readonly string[];
}

interface CallbackResult {
  readonly body: Body;
  readonly frame: Frame;
  readonly path: readonly string[];
}

type Source = Origin | Argument | CallbackResult;

/** A binding or one of its fields can acquire an alias through assignment. */
interface Rebinding {
  /** The value on the right of the assignment. */
  readonly value: ts.Expression;

  /** Projection through the assignment target. */
  readonly targetPath: readonly string[];

  /** Projection through the value, for a destructuring or loop assignment. */
  readonly sourcePath: readonly string[];
}

interface Frame {
  readonly parameters: ReadonlyMap<ts.ParameterDeclaration, readonly Source[]>;
}

/** Assignments indexed by the path from their binding to the target. */
interface RebindingTarget {
  /** Assignments to this exact path. */
  readonly sources: Rebinding[];

  /** Assignments to fields below this path. */
  readonly fields: Map<string, RebindingTarget>;
}

/** One binding and field path in a particular parameter frame. */
interface FieldProjection {
  /** Origins resolved without cutting off an active trace. */
  origins?: Origin[];
}

/** Active syntax nodes and field projections in an origin trace. */
type OriginTrace = ReadonlySet<ts.Node | FieldProjection>;

interface Root {
  readonly kind: "pattern" | "handler";
  readonly call: ts.CallExpression;
  readonly body: Body;
}

type ScanKind = Root["kind"] | "bindings" | "policy";

const arrayMutators = new Set([
  "push",
  "pop",
  "shift",
  "unshift",
  "splice",
  "sort",
  "reverse",
  "fill",
  "copyWithin",
]);
const collectionMutators = new Set([
  "push",
  "remove",
  "insertBefore",
  "insertAfter",
  "moveBefore",
  "moveAfter",
]);
const bulk = new Set([
  "pop",
  "shift",
  "unshift",
  "splice",
  "sort",
  "reverse",
  "fill",
  "copyWithin",
]);
const selectedRow = new Set(["at", "find", "findLast", "pop", "shift"]);
const copiedArray = new Set([
  "filter",
  "slice",
  "toSorted",
  "toReversed",
  "splice",
  "values",
]);
const arrayCallbacks = new Set([
  "map",
  "flatMap",
  "filter",
  "find",
  "findLast",
  "findIndex",
  "findLastIndex",
  "some",
  "every",
  "forEach",
  "sort",
  "toSorted",
  "reduce",
  "reduceRight",
]);
const emptyFrame: Frame = { parameters: new Map() };

function arrayMethod(member: string | undefined): string | undefined {
  const [owner, method] = member?.split(".") ?? [];
  if (owner === "Array" || owner === "ReadonlyArray") return method;
}

/** Gets or creates an entry in the rebinding path index. */
function rebindingTarget<Key>(
  targets: Map<Key, RebindingTarget>,
  key: Key,
): RebindingTarget {
  let target = targets.get(key);
  if (!target) {
    target = { sources: [], fields: new Map() };
    targets.set(key, target);
  }
  return target;
}

/** Yields assignments to prefixes of the requested path, including wildcards. */
function* matchingRebindings(
  target: RebindingTarget,
  path: readonly string[],
  depth = 0,
): IterableIterator<Rebinding> {
  yield* target.sources;
  if (depth === path.length) return;
  const key = path[depth];
  if (key === "[]") {
    for (const field of target.fields.values()) {
      yield* matchingRebindings(field, path, depth + 1);
    }
  } else {
    const field = target.fields.get(key);
    const wildcard = target.fields.get("[]");
    if (field) yield* matchingRebindings(field, path, depth + 1);
    if (wildcard) yield* matchingRebindings(wildcard, path, depth + 1);
  }
}

/** Coalesces branches with the same origin, projection, and write permissions. */
function distinctOrigins(origins: Origin[]): Origin[] {
  if (origins.length < 2) return origins;
  const seen = new Map<Origin["passed"] | Origin["declaration"], Set<string>>();
  return origins.filter(({ kind, path, passed, declaration }) => {
    const owner = passed ?? declaration;
    const keys = seen.get(owner) ?? new Set<string>();
    const key = JSON.stringify([kind, ...path]);
    if (keys.has(key)) return false;
    keys.add(key);
    seen.set(owner, keys);
    return true;
  });
}

export class EffectChecks {
  readonly #symbols: Symbols;
  readonly #schema: SchemaChecks;
  readonly #report: Report;
  readonly #checker: ts.TypeChecker;
  readonly #roots: Root[] = [];
  readonly #calls: ts.CallExpression[] = [];
  readonly #assignments = new Map<ts.Symbol, ts.Expression[]>();
  readonly #rebindings = new Map<ts.Symbol, Rebinding[]>();
  readonly #rebindingTargets = new Map<ts.Declaration, RebindingTarget>();
  readonly #fieldProjections = new WeakMap<
    Frame,
    Map<ts.Declaration, Map<string, FieldProjection>>
  >();
  readonly #writes: { target: ts.Expression; node: ts.Node }[] = [];
  readonly #kept: ts.VariableDeclaration[] = [];
  readonly #closures: Body[] = [];
  readonly #passed = new Map<Body, Set<string>>();
  #passedCount = 0;
  #originCycles = 0;

  constructor(symbols: Symbols, schema: SchemaChecks, report: Report) {
    this.#symbols = symbols;
    this.#schema = schema;
    this.#report = report;
    this.#checker = symbols.checker;
  }

  visit(node: ts.Node): void {
    if (isBody(node) && containingBody(node)) this.#closures.push(node);
    if (ts.isCallExpression(node)) {
      this.#calls.push(node);
      const kind = this.#symbols.callName(node);
      if (kind === "handler" || kind === "pattern") {
        const body = node.arguments[0] &&
          bodyOf(this.#checker, node.arguments[0]);
        if (body) this.#roots.push({ kind, call: node, body });
        else {
          this.#report(
            node.arguments[0] ?? node,
            "LANG-70",
            "The pattern or handler body does not resolve to a declared function.",
            "Pass an inline function or the name of a statically declared helper.",
          );
        }
      }
    }
    if (ts.isVariableDeclaration(node) && this.#schema.kept(node)) {
      this.#kept.push(node);
    }
    const target = writtenTarget(node);
    if (!target) return;
    this.#writes.push({ target, node });
    if (ts.isForOfStatement(node)) {
      this.#recordAssignment(target, node.expression, ["[]"]);
      return;
    }
    this.#recordAssignment(
      target,
      ts.isBinaryExpression(node) && isAssignment(node) &&
        [
          ts.SyntaxKind.EqualsToken,
          ts.SyntaxKind.BarBarEqualsToken,
          ts.SyntaxKind.AmpersandAmpersandEqualsToken,
          ts.SyntaxKind.QuestionQuestionEqualsToken,
        ]
          .includes(node.operatorToken.kind)
        ? node.right
        : undefined,
      [],
    );
  }

  finish(entries: readonly ts.SourceFile[]): void {
    this.#indexRebindings();
    for (const { target, node } of this.#writes) {
      this.#write(
        target,
        node,
        emptyFrame,
        containingBody(node) ? "policy" : "handler",
      );
    }
    for (const call of this.#calls) {
      this.#callWrites(call, emptyFrame, "policy", new Set());
    }
    this.#collectPassedFields();
    for (const closure of this.#closures) {
      walk(closure.body, (node) => {
        if (ts.isIdentifier(node) && containingBody(node) === closure) {
          this.#capture(node, closure);
        }
      });
    }
    for (const root of this.#roots) {
      const frame = this.#rootFrame(root);
      this.#scan(root.body, frame, root.kind, new Set());
      for (const kept of this.#kept) {
        if (containingBody(kept) === root.body && kept.initializer) {
          this.#checkKept(kept.initializer, frame);
        }
      }
    }
    // An imported module may share factories. Check the entry's public exports,
    // including aliases and re-exports, for unbound handlers.
    for (const file of entries) {
      const module = this.#checker.getSymbolAtLocation(file);
      if (!module) continue;
      for (const item of this.#checker.getExportsOfModule(module)) {
        const declaration = unalias(this.#checker, item)?.valueDeclaration;
        const expr = declaration && ts.isExportAssignment(declaration)
          ? declaration.expression
          : constInitializer(declaration);
        if (!expr) continue;
        const call = resolveValue(this.#checker, expr);
        if (
          !ts.isCallExpression(call) ||
          this.#symbols.callName(call) !== "handler"
        ) continue;
        this.#report(
          call,
          "LANG-42",
          "Expose a handler through its pattern's verbs.",
          "Return the bound verb from the pattern, as in `return { submit: submit(state) }`.",
        );
      }
    }
  }

  #recordAssignment(
    initial: ts.Expression,
    value: ts.Expression | undefined,
    path: readonly string[],
  ): void {
    const target = unwrap(initial);
    if (ts.isArrayLiteralExpression(target)) {
      target.elements.forEach((element, index) => {
        this.#recordAssignment(element, value, [...path, String(index)]);
      });
      return;
    }
    if (ts.isObjectLiteralExpression(target)) {
      for (const field of target.properties) {
        if (ts.isPropertyAssignment(field)) {
          this.#recordAssignment(field.initializer, value, [
            ...path,
            this.#field(field.name),
          ]);
        } else if (ts.isShorthandPropertyAssignment(field)) {
          this.#recordAssignment(field.name, value, [...path, field.name.text]);
        }
      }
      return;
    }
    const targetPath: string[] = [];
    let root = target;
    while (
      ts.isPropertyAccessExpression(root) || ts.isElementAccessExpression(root)
    ) {
      targetPath.unshift(memberKey(root, this.#checker) ?? "[]");
      root = unwrap(root.expression);
    }
    if (!ts.isIdentifier(root)) return;
    const symbol = ts.isShorthandPropertyAssignment(root.parent)
      ? this.#checker.getShorthandAssignmentValueSymbol(root.parent)
      : symbolAt(this.#checker, root);
    if (!symbol) return;
    if (!targetPath.length) {
      const assignments = this.#assignments.get(symbol) ?? [];
      assignments.push(root);
      this.#assignments.set(symbol, assignments);
    }
    if (value) {
      const sources = this.#rebindings.get(symbol) ?? [];
      sources.push({ value, targetPath, sourcePath: path });
      this.#rebindings.set(symbol, sources);
    }
  }

  /** Indexes assignments under the binding shared by stable local aliases. */
  #indexRebindings(): void {
    for (const [symbol, sources] of this.#rebindings) {
      const declaration = this.#localObjectBinding(symbol).valueDeclaration;
      if (!declaration) continue;
      const root = rebindingTarget(this.#rebindingTargets, declaration);
      for (const source of sources) {
        let target = root;
        for (const key of source.targetPath) {
          target = rebindingTarget(target.fields, key);
        }
        target.sources.push(source);
      }
    }
    this.#rebindings.clear();
  }

  /** Follows local initializers while both bindings keep the same identity. */
  #localObjectBinding(symbol: ts.Symbol): ts.Symbol {
    const seen = new Set<ts.Symbol>();
    let current = symbol;
    while (!seen.has(current) && !this.#assignments.has(current)) {
      const declaration = current.valueDeclaration;
      if (
        !declaration || !ts.isVariableDeclaration(declaration) ||
        !declaration.initializer || !containingBody(declaration)
      ) break;
      const source = unwrap(declaration.initializer);
      if (!ts.isIdentifier(source)) break;
      const binding = symbolAt(this.#checker, source);
      if (
        !binding?.valueDeclaration ||
        !containingBody(binding.valueDeclaration) ||
        this.#assignments.has(binding)
      ) break;
      seen.add(current);
      current = binding;
    }
    return seen.has(current) ? symbol : current;
  }

  #rootFrame(root: Root): Frame {
    const parameters = new Map<ts.ParameterDeclaration, readonly Origin[]>();
    const kinds = root.kind === "pattern"
      ? ["state", "context"] as const
      : ["event", "state", "context"] as const;
    root.body.parameters.forEach((parameter, index) => {
      const kind = kinds[index];
      if (kind) {
        parameters.set(parameter, [{
          kind,
          path: [],
          passed: this.#passed.get(root.body),
        }]);
      }
    });
    return { parameters };
  }

  #field(name: ts.PropertyName | ts.BindingName): string {
    if (
      ts.isIdentifier(name) || ts.isStringLiteralLike(name) ||
      ts.isNumericLiteral(name)
    ) return name.text;
    if (ts.isComputedPropertyName(name)) {
      const type = this.#checker.getTypeAtLocation(name.expression);
      if (type.isStringLiteral() || type.isNumberLiteral()) {
        return String(type.value);
      }
    }
    return "[]";
  }

  /** Interns a field projection for active traces and completed results. */
  #fieldProjection(
    declaration: ts.Declaration,
    frame: Frame,
    path: readonly string[],
  ): FieldProjection {
    const bindings = this.#fieldProjections.get(frame) ??
      new Map<ts.Declaration, Map<string, FieldProjection>>();
    const fields = bindings.get(declaration) ??
      new Map<string, FieldProjection>();
    const key = JSON.stringify(path);
    const projection = fields.get(key) ?? {};
    fields.set(key, projection);
    bindings.set(declaration, fields);
    this.#fieldProjections.set(frame, bindings);
    return projection;
  }

  /** Marks enclosing resolutions as dependent on the active trace. */
  #stopOriginCycle(): Origin[] {
    this.#originCycles++;
    return [];
  }

  #declarationOrigins(
    declaration: ts.Declaration | undefined,
    frame: Frame,
    seen: OriginTrace,
    suffix: readonly string[],
  ): Origin[] {
    if (!declaration) return [];
    if (seen.has(declaration)) return this.#stopOriginCycle();
    const target = this.#rebindingTargets.get(declaration);
    const projection = target &&
      this.#fieldProjection(declaration, frame, suffix);
    if (projection && seen.has(projection)) return this.#stopOriginCycle();
    if (projection?.origins) return projection.origins;
    const cycles = this.#originCycles;
    const path = new Set(seen).add(declaration);
    const result: Origin[][] = [];
    if (
      ts.isVariableDeclaration(declaration) || ts.isParameter(declaration) ||
      ts.isBindingElement(declaration)
    ) {
      const fieldPath = projection && suffix.length
        ? new Set(seen).add(projection)
        : seen;
      for (const source of target ? matchingRebindings(target, suffix) : []) {
        // Track the projection so a field assignment can read a sibling field.
        const sourceSeen = source.targetPath.length ? fieldPath : path;
        result.push(
          this.#origins(source.value, frame, sourceSeen, [
            ...source.sourcePath,
            ...suffix.slice(source.targetPath.length),
          ]),
        );
      }
      if (declaration.initializer) {
        result.push(
          this.#origins(declaration.initializer, frame, path, suffix),
        );
      }
    }
    if (ts.isBindingElement(declaration)) {
      const array = ts.isArrayBindingPattern(declaration.parent);
      if (!declaration.dotDotDotToken || suffix.length) {
        const key = array
          ? String(declaration.parent.elements.indexOf(declaration))
          : this.#field(declaration.propertyName ?? declaration.name);
        const projection = declaration.dotDotDotToken
          ? array ? ["[]", ...suffix.slice(1)] : suffix
          : [key, ...suffix];
        result.push(
          this.#declarationOrigins(
            declaration.parent.parent,
            frame,
            path,
            projection,
          ),
        );
      }
    } else if (ts.isVariableDeclaration(declaration)) {
      if (!containingBody(declaration)) {
        result.push([{ kind: "module", declaration, path: suffix }]);
      }
      const list = declaration.parent;
      if (
        ts.isVariableDeclarationList(list) && ts.isForOfStatement(list.parent)
      ) {
        result.push(
          this.#origins(list.parent.expression, frame, path, [
            "[]",
            ...suffix,
          ]),
        );
      }
    } else if (ts.isParameter(declaration)) {
      for (const source of frame.parameters.get(declaration) ?? []) {
        const projection = [...source.path, ...suffix];
        if ("expression" in source) {
          result.push(
            this.#origins(source.expression, source.frame, path, projection),
          );
        } else if ("body" in source) {
          result.push(
            this.#returnOrigins(source.body, source.frame, path, projection),
          );
        } else {
          result.push([{ ...source, path: projection }]);
        }
      }
    }
    const origins = distinctOrigins(result.flat());
    if (projection && cycles === this.#originCycles) {
      projection.origins = origins;
    }
    return origins;
  }

  #origins(
    initial: ts.Expression,
    frame: Frame,
    seen: OriginTrace = new Set(),
    suffix: readonly string[] = [],
  ): Origin[] {
    const expression = unwrap(initial);
    if (seen.has(expression)) return this.#stopOriginCycle();
    const path = new Set(seen).add(expression);
    const trace = (value: ts.Expression, rest = suffix) =>
      this.#origins(value, frame, path, rest);
    if (
      ts.isPropertyAccessExpression(expression) ||
      ts.isElementAccessExpression(expression)
    ) {
      const key = memberKey(expression, this.#checker) ?? "[]";
      return trace(expression.expression, [key, ...suffix]);
    }
    if (ts.isIdentifier(expression)) {
      return this.#declarationOrigins(
        symbolAt(this.#checker, expression)?.valueDeclaration,
        frame,
        path,
        suffix,
      );
    }
    if (suffix.length && ts.isObjectLiteralExpression(expression)) {
      const [key, ...rest] = suffix;
      return expression.properties.flatMap((field) => {
        if (ts.isSpreadAssignment(field)) return trace(field.expression);
        if (key !== "[]" && this.#field(field.name) !== key) return [];
        if (ts.isPropertyAssignment(field)) {
          return trace(field.initializer, rest);
        }
        return ts.isShorthandPropertyAssignment(field)
          ? this.#declarationOrigins(
            this.#checker.getShorthandAssignmentValueSymbol(field)
              ?.valueDeclaration,
            frame,
            path,
            rest,
          )
          : [];
      });
    }
    if (suffix.length && ts.isArrayLiteralExpression(expression)) {
      const [key, ...rest] = suffix;
      const hasSpread = expression.elements.some(ts.isSpreadElement);
      return expression.elements.flatMap((element, index) =>
        ts.isSpreadElement(element)
          ? trace(element.expression, ["[]", ...rest])
          : hasSpread || key === "[]" || key === String(index)
          ? trace(element, rest)
          : []
      );
    }
    if (ts.isConditionalExpression(expression)) {
      return [...trace(expression.whenTrue), ...trace(expression.whenFalse)];
    }
    if (ts.isBinaryExpression(expression)) {
      switch (expression.operatorToken.kind) {
        case ts.SyntaxKind.BarBarToken:
        case ts.SyntaxKind.AmpersandAmpersandToken:
        case ts.SyntaxKind.QuestionQuestionToken:
          return [...trace(expression.left), ...trace(expression.right)];
        case ts.SyntaxKind.EqualsToken:
        case ts.SyntaxKind.CommaToken:
          return trace(expression.right);
      }
    }
    if (!ts.isCallExpression(expression)) return [];

    const callee = resolveValue(this.#checker, expression.expression);
    const member = this.#symbols.libraryMember(symbolAt(this.#checker, callee));
    if (member === "ObjectConstructor.assign" && expression.arguments[0]) {
      const sources = suffix.length
        ? expression.arguments
        : expression.arguments.slice(0, 1);
      return sources.flatMap((source) => trace(source));
    }
    if (
      member === "ArrayConstructor.from" && suffix.length &&
      expression.arguments[0]
    ) {
      const [array] = expression.arguments;
      const [, ...rest] = suffix;
      const callback = this.#arrayCallback(expression, "from", array, frame);
      return callback
        ? this.#returnOrigins(callback.body, callback.frame, path, rest)
        : trace(array, ["[]", ...rest]);
    }
    if (
      ts.isPropertyAccessExpression(callee) ||
      ts.isElementAccessExpression(callee)
    ) {
      const method = arrayMethod(member);
      if (method && selectedRow.has(method)) {
        return trace(callee.expression, ["[]", ...suffix]);
      }
      if (
        method === "sort" || method === "reverse" || method === "fill" ||
        method === "copyWithin"
      ) {
        return trace(callee.expression);
      }
      if (method === "reduce" || method === "reduceRight") {
        const callback = this.#arrayCallback(
          expression,
          method,
          callee.expression,
          frame,
        );
        return callback
          ? this.#returnOrigins(callback.body, callback.frame, path, suffix)
          : [];
      }
      if (method && suffix.length) {
        const [, ...rest] = suffix;
        if (method === "concat") {
          return [
            ...trace(callee.expression, ["[]", ...rest]),
            ...expression.arguments.flatMap((argument) =>
              trace(
                argument,
                this.#array(this.#checker.getTypeAtLocation(argument))
                  ? ["[]", ...rest]
                  : rest,
              )
            ),
          ];
        }
        if (method === "with" || method === "toSpliced") {
          return [
            ...trace(callee.expression, ["[]", ...rest]),
            ...expression.arguments.slice(method === "with" ? 1 : 2)
              .flatMap((argument) => trace(argument, rest)),
          ];
        }
        if (copiedArray.has(method)) {
          return trace(callee.expression, ["[]", ...rest]);
        }
        if (method === "flat") {
          const depth = expression.arguments[0] &&
            this.#checker.getTypeAtLocation(expression.arguments[0]);
          const receiver = this.#checker.getTypeAtLocation(callee.expression);
          const projection = ["[]"];
          let element = this.#checker.getIndexTypeOfType(
            receiver,
            ts.IndexKind.Number,
          );
          let remaining = depth?.isNumberLiteral() ? depth.value : 1;
          while (remaining-- > 0 && element && this.#array(element)) {
            projection.push("[]");
            const nested = this.#checker.getIndexTypeOfType(
              element,
              ts.IndexKind.Number,
            );
            if (nested === element) break;
            element = nested;
          }
          return trace(callee.expression, [...projection, ...rest]);
        }
        if (method === "entries" && rest.length && rest[0] !== "0") {
          return trace(callee.expression, ["[]", ...rest.slice(1)]);
        }
        if (method === "map" || method === "flatMap") {
          const callback = this.#arrayCallback(
            expression,
            method,
            callee.expression,
            frame,
          );
          if (callback) {
            return [
              ...this.#returnOrigins(callback.body, callback.frame, path, rest),
              ...method === "flatMap"
                ? this.#returnOrigins(callback.body, callback.frame, path, [
                  "[]",
                  ...rest,
                ])
                : [],
            ];
          }
        }
      }
    }
    const helper = bodyOf(this.#checker, callee);
    return helper
      ? this.#returnOrigins(
        helper,
        this.#helperFrame(helper, expression.arguments, frame),
        path,
        suffix,
      )
      : [];
  }

  #returnOrigins(
    body: Body,
    frame: Frame,
    seen: OriginTrace,
    suffix: readonly string[],
  ): Origin[] {
    if (seen.has(body)) return this.#stopOriginCycle();
    const path = new Set(seen).add(body);
    const result: Origin[][] = [];
    forEachReturnExpression(body, (expression) => {
      result.push(this.#origins(expression, frame, path, suffix));
    });
    return result.flat();
  }

  #arrayCallback(
    node: ts.CallExpression,
    method: string,
    array: ts.Expression,
    frame: Frame,
  ): { body: Body; frame: Frame } | undefined {
    const argument = node.arguments[method === "from" ? 1 : 0];
    const body = argument && bodyOf(this.#checker, argument);
    if (!body) return undefined;
    const parameters = new Map(frame.parameters);
    const bind = (index: number, ...sources: Source[]) => {
      const parameter = body.parameters[index];
      if (parameter) parameters.set(parameter, sources);
    };
    const receiver = { expression: array, frame, path: [] };
    const element = { ...receiver, path: ["[]"] };
    if (method === "sort" || method === "toSorted") {
      bind(0, element);
      bind(1, element);
    } else if (method === "reduce" || method === "reduceRight") {
      const initial = node.arguments[1];
      bind(
        0,
        initial ? { expression: initial, frame, path: [] } : element,
        { body, frame: { parameters }, path: [] },
      );
      bind(1, element);
      bind(3, receiver);
    } else {
      bind(0, element);
      if (method !== "from") bind(2, receiver);
    }
    return { body, frame: { parameters } };
  }

  #scanArrayCallback(
    node: ts.CallExpression,
    method: string,
    receiver: ts.Expression,
    frame: Frame,
    kind: ScanKind,
    active: Set<Body>,
    from?: ts.Node,
  ): void {
    const callback = this.#arrayCallback(node, method, receiver, frame);
    if (callback) {
      this.#scan(callback.body, callback.frame, kind, active, from ?? node);
      return;
    }
    const argument = node.arguments[method === "from" ? 1 : 0];
    if (!argument || kind === "bindings") return;
    const target = resolveValue(this.#checker, argument);
    const type = this.#checker.getNonNullableType(
      this.#checker.getTypeAtLocation(target),
    );
    if (
      !type.getCallSignatures().length ||
      this.#symbols.librarySymbol(symbolAt(this.#checker, target))
    ) {
      return;
    }
    if (
      kind === "policy" &&
      !this.#origins(receiver, frame, new Set(), ["[]"]).some((
        { declaration },
      ) => declaration && this.#schema.isPolicyConstant(declaration))
    ) return;
    this.#report(
      argument,
      "LANG-70",
      "The array callback does not resolve to a declared function.",
      "Pass an inline function or a statically declared helper so its writes can be checked.",
    );
  }

  #helperFrame(
    body: Body,
    args: readonly ts.Expression[],
    caller: Frame,
  ): Frame {
    const parameters = new Map(caller.parameters);
    body.parameters.forEach((parameter, index) => {
      if (args[index]) {
        parameters.set(parameter, [{
          expression: args[index],
          frame: caller,
          path: [],
        }]);
      }
    });
    return { parameters };
  }

  #patternBody(
    expression: ts.Expression,
    seen = new Set<ts.Node>(),
  ): Body | undefined {
    const value = resolveValue(this.#checker, expression);
    if (seen.has(value) || !ts.isCallExpression(value)) return undefined;
    seen.add(value);
    if (this.#symbols.callName(value) === "pattern") {
      return this.#roots.find((root) => root.call === value)?.body;
    }
    const receiver = this.#bindReceiver(
      resolveValue(this.#checker, value.expression),
    );
    if (receiver) return this.#patternBody(receiver, seen);
  }

  /** Returns the receiver of the authoring language's partial application. */
  #bindReceiver(target: ts.Expression): ts.Expression | undefined {
    if (
      (ts.isPropertyAccessExpression(target) ||
        ts.isElementAccessExpression(target)) &&
      this.#symbols.authoringMember(symbolAt(this.#checker, target)) ===
        "PatternRef.bind"
    ) return target.expression;
  }

  #collectPassedFields(): void {
    // A handler can inherit a passed field through multiple pattern applications.
    let count: number;
    do {
      count = this.#passedCount;
      for (const root of this.#roots) {
        this.#scan(root.body, this.#rootFrame(root), "bindings", new Set());
      }
    } while (count !== this.#passedCount);
  }

  #bindField(body: Body, name: string, origins: readonly Origin[]): void {
    if (!origins.some(({ kind }) => kind === "state")) return;
    const fields = this.#passed.get(body) ?? new Set<string>();
    if (fields.has(name)) return;
    fields.add(name);
    this.#passed.set(body, fields);
    this.#passedCount++;
  }

  #bindInput(
    body: Body,
    input: ts.Expression,
    frame: Frame,
    handler = false,
  ): void {
    for (
      const { name } of this.#checker.getTypeAtLocation(input).getProperties()
    ) {
      const origins = this.#origins(input, frame, new Set(), [name]);
      this.#bindField(
        body,
        name,
        handler
          ? origins.filter(({ path, passed }) =>
            path.length && passed?.has(path[0])
          )
          : origins,
      );
    }
  }

  #bindJsx(
    element: ts.JsxOpeningElement | ts.JsxSelfClosingElement,
    frame: Frame,
  ): void {
    if (ts.isJsxNamespacedName(element.tagName)) return;
    const body = this.#patternBody(element.tagName);
    if (!body) return;
    for (const attribute of element.attributes.properties) {
      if (ts.isJsxSpreadAttribute(attribute)) {
        this.#bindInput(body, attribute.expression, frame);
      } else if (
        ts.isIdentifier(attribute.name) && attribute.initializer &&
        ts.isJsxExpression(attribute.initializer) &&
        attribute.initializer.expression
      ) {
        this.#bindField(
          body,
          attribute.name.text,
          this.#origins(attribute.initializer.expression, frame),
        );
      }
    }
  }

  #scan(
    body: Body,
    frame: Frame,
    kind: ScanKind,
    active: Set<Body>,
    from?: ts.Node,
  ): void {
    if (active.has(body)) return;
    const path = new Set(active).add(body);
    const visit = (node: ts.Node): void => {
      if (isBody(node)) {
        if (
          kind === "bindings" && ts.isJsxExpression(node.parent) &&
          ts.isJsxAttribute(node.parent.parent) &&
          this.#symbols.isJsxEvent(node.parent.parent)
        ) {
          this.#scan(node, frame, kind, path, from);
        }
        return;
      }
      if (kind === "bindings") {
        if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
          this.#bindJsx(node, frame);
        }
      } else {
        const target = writtenTarget(node);
        if (target) this.#write(target, node, frame, kind, from);
      }
      if (ts.isCallExpression(node)) {
        this.#callWrites(node, frame, kind, path, from);
      }
      ts.forEachChild(node, visit);
    };
    visit(body.body);
  }

  #capture(node: ts.Identifier, closure: Body): void {
    const symbol = symbolAt(this.#checker, node);
    const declaration = symbol?.valueDeclaration;
    if (
      !symbol || !declaration ||
      containingBody(declaration) === closure
    ) return;
    if (
      this.#assignments.get(symbol)?.some((target) =>
        target.getSourceFile() === closure.getSourceFile() &&
        target.getStart() > closure.getStart()
      )
    ) {
      this.#report(
        node,
        "LANG-71",
        "A captured binding can change after the closure is created.",
        "Copy the value into a `const snapshot = value` before creating the closure.",
      );
    }
  }

  #write(
    initial: ts.Expression,
    node: ts.Node,
    frame: Frame,
    kind: ScanKind,
    from?: ts.Node,
  ): void {
    const target = unwrap(initial);
    if (
      ts.isArrayLiteralExpression(target) ||
      ts.isObjectLiteralExpression(target)
    ) {
      for (
        const element of ts.isArrayLiteralExpression(target)
          ? target.elements
          : target.properties
      ) {
        if (ts.isPropertyAssignment(element)) {
          this.#write(element.initializer, node, frame, kind, from);
        } else if (ts.isShorthandPropertyAssignment(element)) {
          const binding = this.#checker.getShorthandAssignmentValueSymbol(
            element,
          );
          this.#writeBinding(binding, element.name, frame, kind);
        } else if (ts.isExpression(element)) {
          this.#write(element, node, frame, kind, from);
        }
      }
      return;
    }
    if (ts.isIdentifier(target)) {
      this.#writeBinding(symbolAt(this.#checker, target), target, frame, kind);
      return;
    }
    if (
      ts.isPropertyAccessExpression(target) ||
      ts.isElementAccessExpression(target)
    ) {
      const key = memberKey(target, this.#checker) ?? "[]";
      const origins = this.#origins(target.expression, frame).map((origin) => ({
        ...origin,
        path: [...origin.path, key],
      }));
      const receiver = this.#checker.getTypeAtLocation(target.expression);
      if (kind !== "policy") {
        this.#checkIssuer(symbolAt(this.#checker, target), target);
      }
      if (kind !== "policy" && key === "length" && this.#array(receiver)) {
        this.#report(
          target,
          "LANG-37",
          "An array length is not an assignable field.",
          "For a local array, use `items.splice(newLength)`; for stored rows, remove occurrences by reference.",
        );
      } else if (
        kind !== "policy" && ts.isElementAccessExpression(target) &&
        origins.some(({ kind }) => kind === "state") &&
        this.#isCollection(receiver)
      ) {
        this.#report(
          target,
          "LANG-37",
          "Assigning a collection index rewrites membership.",
          "Update a row's typed field or change membership with `rows.remove(row)` and `rows.push(row)`.",
        );
      }
      for (const origin of origins) {
        this.#checkWrite(origin, target, node, kind, from);
      }
    }
  }

  #writeBinding(
    symbol: ts.Symbol | undefined,
    target: ts.Identifier,
    frame: Frame,
    kind: ScanKind,
  ): void {
    const declaration = symbol?.valueDeclaration;
    if (!declaration) return;
    if (ts.isVariableDeclaration(declaration) && !containingBody(declaration)) {
      this.#checkWrite(
        { kind: "module", declaration, path: [] },
        target,
        target,
        kind,
      );
    } else if (
      kind !== "policy" && ts.isBindingElement(declaration) &&
      this.#declarationOrigins(declaration, frame, new Set(), []).some((
        { kind },
      ) => kind === "state")
    ) {
      this.#report(
        target,
        "LANG-36",
        "An assignment to a destructured field changes only the local binding.",
        "Write through the typed row, as in `state.field = value`, or use `field.set(value)`.",
      );
    }
  }

  #checkIssuer(symbol: ts.Symbol | undefined, node: ts.Node): void {
    if (
      !symbol?.declarations?.some((declaration) =>
        ts.isPropertySignature(declaration) &&
        ts.isInterfaceDeclaration(declaration.parent) &&
        this.#symbols.isNamed(
          symbolAt(this.#checker, declaration.parent.name),
          "Statement",
        )
      )
    ) return;
    this.#report(
      node,
      "LANG-15",
      "The runtime assigns a statement's issuer.",
      "Supply only the statement's data fields; read the actor from `context.issuer`.",
    );
  }

  #checkWrite(
    origin: Origin,
    target: ts.Node,
    node: ts.Node,
    kind: ScanKind,
    from?: ts.Node,
  ): void {
    if (
      origin.kind === "module" && origin.declaration &&
      this.#schema.isPolicyConstant(origin.declaration)
    ) {
      this.#report(
        target,
        "LANG-27",
        "A constant used in a policy cannot change after initialization.",
        "Keep the policy atom and its contents immutable, or declare the policy with a literal tuple type.",
      );
    }
    if (kind === "policy") return;
    if (origin.kind === "module") {
      this.#report(
        target,
        "LANG-35",
        "A write cannot change module-level state.",
        "Move the mutable value into a scoped field such as `PerSpace<Value>`.",
      );
    } else if (origin.kind === "context") {
      this.#report(
        target,
        "LANG-33",
        "Runtime context is read-only.",
        "Copy a context value to a function-local binding for local computation.",
      );
    } else if (
      (origin.kind === "state" || origin.kind === "event") &&
      kind === "pattern"
    ) {
      this.#report(
        from ?? node,
        "LANG-46",
        "A derived value reaches a write to pattern data.",
        "Move the write into a synchronous `handler<Event, State>(body)` and return its bound verb.",
      );
    } else if (
      origin.kind === "state" && origin.path.length &&
      origin.passed?.has(origin.path[0])
    ) {
      this.#report(
        target,
        "LANG-16",
        "Writing a passed field requires a writable reference.",
        "Declare the passed field as `Writable<T>` and write with `field.set(value)`.",
      );
    }
  }

  #array(type: ts.Type): boolean {
    return this.#checker.isArrayType(type) || this.#checker.isTupleType(type) ||
      (type.isUnionOrIntersection() &&
        type.types.some((part) => this.#array(part)));
  }

  #isCollection(type: ts.Type): boolean {
    return this.#symbols.isType(type, "Collection") ||
      this.#symbols.isType(type, "Members") ||
      (this.#array(type) &&
        !!this.#checker.getIndexTypeOfType(type, ts.IndexKind.Number) &&
        this.#schema.isRow(
          this.#checker.getIndexTypeOfType(type, ts.IndexKind.Number)!,
        ));
  }

  #callWrites(
    node: ts.CallExpression,
    frame: Frame,
    kind: ScanKind,
    active: Set<Body>,
    from?: ts.Node,
  ): void {
    const target = resolveValue(this.#checker, node.expression);
    if (
      this.#symbols.callName(node) === "handler" ||
      this.#symbols.callName(node) === "pattern"
    ) return;
    if (kind === "bindings" && node.arguments[0]) {
      const applied = this.#patternBody(this.#bindReceiver(target) ?? target);
      if (applied) this.#bindInput(applied, node.arguments[0], frame);
      const handler = ts.isCallExpression(target) &&
        this.#roots.find((root) =>
          root.kind === "handler" && root.call === target
        );
      if (handler) {
        this.#bindInput(handler.body, node.arguments[0], frame, true);
      }
    }
    const helper = bodyOf(this.#checker, target);
    if (helper && !this.#symbols.isAuthoringDeclaration(helper)) {
      this.#scan(
        helper,
        this.#helperFrame(helper, node.arguments, frame),
        kind,
        active,
        from ?? node,
      );
    }
    const symbol = symbolAt(this.#checker, target);
    const method = this.#symbols.libraryMember(symbol);
    const authoring = this.#symbols.authoringMember(symbol);
    const array = arrayMethod(method);
    if (
      ts.isPropertyAccessExpression(target) ||
      ts.isElementAccessExpression(target)
    ) {
      if (array && arrayCallbacks.has(array)) {
        this.#scanArrayCallback(
          node,
          array,
          target.expression,
          frame,
          kind,
          active,
          from,
        );
      } else if (method === "ArrayConstructor.from" && node.arguments[0]) {
        this.#scanArrayCallback(
          node,
          "from",
          node.arguments[0],
          frame,
          kind,
          active,
          from,
        );
      } else if (
        method === "String.replace" || method === "String.replaceAll"
      ) {
        const argument = node.arguments[1];
        const callback = argument && bodyOf(this.#checker, argument);
        if (callback) {
          this.#scan(
            callback,
            frame,
            kind === "handler" ? "pattern" : kind,
            active,
            from ?? node,
          );
        }
      }
    }

    if (kind === "bindings") return;

    if (method === "ObjectConstructor.assign" && node.arguments[0]) {
      const [receiver, ...patches] = node.arguments;
      const origins = this.#origins(receiver, frame);
      const row = this.#checker.getTypeAtLocation(receiver);
      if (
        kind !== "policy" &&
        origins.some(({ kind }) => kind === "state" || kind === "event")
      ) {
        for (const patch of patches) {
          const type = this.#checker.getTypeAtLocation(patch);
          const fields = type.getProperties();
          const mismatched = fields.some((field) => {
            const destination = row.getProperty(field.name);
            if (!destination) return true;
            const expected = this.#checker.getTypeOfSymbolAtLocation(
              destination,
              receiver,
            );
            const actual = this.#checker.getTypeOfSymbolAtLocation(
              field,
              patch,
            );
            return (actual.isUnion() ? actual.types : [actual]).some((part) =>
              !(field.flags & ts.SymbolFlags.Optional &&
                part.flags & ts.TypeFlags.Undefined) &&
              !this.#checker.isTypeAssignableTo(part, expected)
            );
          });
          if (this.#checker.getIndexInfosOfType(type).length || mismatched) {
            this.#report(
              patch,
              "LANG-19",
              "The patch must name only fields of the target row and supply compatible values.",
              "Declare the patch as `Partial<Row>` and supply known fields of the target row.",
            );
          }
          for (const field of fields) {
            this.#checkIssuer(row.getProperty(field.name), patch);
            for (const origin of origins) {
              if (origin.kind === "state" && origin.path.length === 0) {
                this.#checkWrite(
                  { ...origin, path: [field.name] },
                  patch,
                  node,
                  kind,
                  from,
                );
              }
            }
          }
        }
      }
      for (const origin of origins) {
        this.#checkWrite(origin, receiver, node, kind, from);
      }
    }
    if (
      kind === "pattern" &&
      this.#symbols.isType(this.#checker.getTypeAtLocation(target), "Verb")
    ) {
      this.#report(
        from ?? node,
        "LANG-46",
        "A derived value cannot send a verb.",
        "Send the event in a handler or bind the verb to a JSX event.",
      );
    }
    if (
      !ts.isPropertyAccessExpression(target) &&
      !ts.isElementAccessExpression(target)
    ) return;
    const writable = authoring === "Writable.set";
    const collection = authoring?.startsWith("Collection.") &&
      collectionMutators.has(authoring.slice("Collection.".length));
    const local = method === "Map.set" || method === "Map.delete" ||
      method === "Map.clear" ||
      method === "Set.add" || method === "Set.delete" || method === "Set.clear";
    if (
      !(writable || collection || local || (array && arrayMutators.has(array)))
    ) return;
    const origins = this.#origins(target.expression, frame);
    if (
      kind !== "policy" && array && bulk.has(array) &&
      origins.some(({ kind }) => kind === "state") &&
      this.#isCollection(this.#checker.getTypeAtLocation(target.expression))
    ) {
      this.#report(
        node,
        "LANG-37",
        "This operation rewrites stored collection order or membership in bulk.",
        "Use `rows.toSorted(compare)` for a view, or move and remove rows by reference in a handler.",
      );
    }
    if (writable && kind === "handler") return;
    for (const origin of origins) {
      this.#checkWrite(origin, target, node, kind, from);
    }
  }

  #checkKept(initializer: ts.Expression, frame: Frame): void {
    if (
      this.#origins(initializer, frame).some(({ kind }) => kind === "state")
    ) {
      this.#report(
        initializer,
        "LANG-83",
        "A stored collection is already kept.",
        "Read the stored collection directly, or mark a separate `rows.filter(predicate)` result as `Kept<Row[]>`.",
      );
      return;
    }
    const seen = new Set<ts.Node>();
    const scan = (node: ts.Node, local: Frame): void => {
      if (
        ts.isIdentifier(node) || ts.isPropertyAccessExpression(node) ||
        ts.isElementAccessExpression(node)
      ) {
        if (
          this.#origins(node, local).some(({ kind }) => kind === "context") ||
          this.#isPersonal(this.#checker.getTypeAtLocation(node))
        ) {
          this.#report(
            initializer,
            "LANG-83",
            "A kept collection must be independent of viewer, session, and time context.",
            "Remove the `Kept` annotation or derive the result from space-scoped inputs.",
          );
        }
        const value = constInitializer(
          symbolAt(this.#checker, node)?.valueDeclaration,
        );
        if (value && ts.isIdentifier(node) && !seen.has(value)) {
          seen.add(value);
          scan(value, local);
        }
      }
      if (ts.isCallExpression(node)) {
        const name = this.#symbols.callName(node);
        if (
          name === "searchText" || name === "nearest" ||
          this.#isNumberReduce(node)
        ) {
          this.#report(
            initializer,
            "LANG-83",
            "A kept collection uses an operator without an incremental form.",
            "Remove `Kept` or use a supported incremental map, filter, or exact integer aggregate.",
          );
        }
        const helper = bodyOf(this.#checker, node.expression);
        if (
          helper && !this.#symbols.isAuthoringDeclaration(helper) &&
          !seen.has(helper)
        ) {
          seen.add(helper);
          scan(helper.body, this.#helperFrame(helper, node.arguments, local));
        }
      }
      ts.forEachChild(node, (child) => scan(child, local));
    };
    scan(initializer, frame);
  }

  #isPersonal(type: ts.Type): boolean {
    for (const name of ["PerUser", "PerSession"]) {
      if (this.#symbols.isType(type, name)) return true;
    }
    if (
      type.isUnionOrIntersection() &&
      type.types.some((part) => this.#isPersonal(part))
    ) return true;
    return type.getProperties().some((property) =>
      property.declarations?.some((declaration) =>
        this.#symbols.isAuthoringDeclaration(declaration) &&
        ts.isPropertySignature(declaration) &&
        ts.isComputedPropertyName(declaration.name)
      ) &&
      this.#checker.getTypeOfSymbolAtLocation(
        property,
        property.declarations![0],
      ).isUnion() &&
      (this.#checker.getTypeOfSymbolAtLocation(
        property,
        property.declarations![0],
      ) as ts.UnionType).types.some((part) =>
        part.isStringLiteral() &&
        (part.value === "user" || part.value === "session")
      )
    );
  }

  #isNumberReduce(node: ts.CallExpression): boolean {
    const member = this.#symbols.libraryMember(
      symbolAt(this.#checker, node.expression),
    );
    return !!member && /\.(reduce|reduceRight)$/u.test(member) &&
      !!(this.#checker.getTypeAtLocation(node).flags & ts.TypeFlags.NumberLike);
  }
}
