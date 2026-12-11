/** Checks writes and context reads through authored function bodies. */

import ts from "typescript";

import type { Report } from "./diagnostic.ts";
import type { SchemaChecks } from "./schema.ts";
import {
  type Body,
  bodyOf,
  constInitializer,
  containingBody,
  isBody,
  memberKey,
  resolveValue,
  symbolAt,
  type Symbols,
  unwrap,
  walk,
  writtenTarget,
} from "./symbols.ts";

interface Origin {
  readonly kind: "state" | "event" | "context" | "module";
  readonly path: readonly string[];
  readonly passed?: ReadonlySet<string>;
}

interface Argument {
  readonly expression: ts.Expression;
  readonly frame: Frame;
}

interface Frame {
  readonly parameters: ReadonlyMap<ts.ParameterDeclaration, Origin | Argument>;
}

interface Root {
  readonly kind: "pattern" | "handler";
  readonly call: ts.CallExpression;
  readonly body: Body;
}

const mutators = new Set([
  "push",
  "pop",
  "shift",
  "unshift",
  "splice",
  "sort",
  "reverse",
  "fill",
  "copyWithin",
  "remove",
  "insertBefore",
  "insertAfter",
  "moveBefore",
  "moveAfter",
  "set",
  "add",
  "delete",
  "clear",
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
const selectedRow = new Set(["at", "find", "findLast"]);

export class EffectChecks {
  readonly #symbols: Symbols;
  readonly #schema: SchemaChecks;
  readonly #report: Report;
  readonly #checker: ts.TypeChecker;
  readonly #roots: Root[] = [];
  readonly #calls: ts.CallExpression[] = [];
  readonly #elements: (ts.JsxOpeningElement | ts.JsxSelfClosingElement)[] = [];
  readonly #assignments = new Map<ts.Symbol, ts.Expression[]>();
  readonly #kept: ts.VariableDeclaration[] = [];
  readonly #closures: Body[] = [];
  readonly #passed = new Map<Body, Set<string>>();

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
      }
    }
    if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
      this.#elements.push(node);
    }
    if (ts.isVariableDeclaration(node) && this.#schema.kept(node)) {
      this.#kept.push(node);
    }
    const target = writtenTarget(node);
    if (!target) return;
    if (!containingBody(node)) {
      this.#write(target, node, { parameters: new Map() }, "handler");
    }
    const symbol = symbolAt(this.#checker, target);
    if (ts.isIdentifier(target) && symbol) {
      const assignments = this.#assignments.get(symbol) ?? [];
      assignments.push(target);
      this.#assignments.set(symbol, assignments);
    }
  }

  finish(): void {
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
    for (const root of this.#roots) {
      if (root.kind !== "handler") continue;
      const declaration = root.call.parent;
      const statement = ts.isVariableDeclaration(declaration) &&
        declaration.parent.parent;
      if (
        statement && ts.isVariableStatement(statement) &&
        ts.getModifiers(statement)?.some((modifier) =>
          modifier.kind === ts.SyntaxKind.ExportKeyword
        )
      ) {
        this.#report(
          root.call,
          "LANG-42",
          "Expose a handler through its pattern's verbs.",
          "Return the bound verb from the pattern, as in `return { submit: submit(state) }`.",
        );
      }
      if (ts.isExportAssignment(declaration)) {
        this.#report(
          root.call,
          "LANG-42",
          "Expose a handler through its pattern's verbs.",
          "Declare a pattern and return the bound verb from its body.",
        );
      }
    }
  }

  #rootFrame(root: Root): Frame {
    const parameters = new Map<ts.ParameterDeclaration, Origin>();
    const kinds = root.kind === "pattern"
      ? ["state", "context"] as const
      : ["event", "state", "context"] as const;
    root.body.parameters.forEach((parameter, index) => {
      const kind = kinds[index];
      if (kind) {
        parameters.set(parameter, {
          kind,
          path: [],
          passed: this.#passed.get(root.body),
        });
      }
    });
    return { parameters };
  }

  #binding(
    declaration: ts.BindingElement,
    frame: Frame,
    seen: Set<ts.Node>,
    suffix: readonly string[],
  ): Origin | undefined {
    if (declaration.dotDotDotToken) return undefined;
    const name = declaration.propertyName ?? declaration.name;
    const key = ts.isArrayBindingPattern(declaration.parent)
      ? String(declaration.parent.elements.indexOf(declaration))
      : ts.isIdentifier(name) || ts.isStringLiteralLike(name) ||
          ts.isNumericLiteral(name)
      ? name.text
      : ts.isComputedPropertyName(name)
      ? this.#checker.getTypeAtLocation(name.expression)
      : undefined;
    const field = typeof key === "string"
      ? key
      : key?.isLiteral()
      ? String(key.value)
      : undefined;
    if (field === undefined) return undefined;
    return this.#declarationOrigin(declaration.parent.parent, frame, seen, [
      field,
      ...suffix,
    ]);
  }

  #declarationOrigin(
    declaration: ts.Declaration | undefined,
    frame: Frame,
    seen: Set<ts.Node>,
    suffix: readonly string[],
  ): Origin | undefined {
    if (!declaration || seen.has(declaration)) return undefined;
    const path = new Set(seen).add(declaration);
    if (ts.isBindingElement(declaration)) {
      return this.#binding(declaration, frame, path, suffix);
    }
    if (ts.isVariableDeclaration(declaration) && declaration.initializer) {
      if (!containingBody(declaration)) return { kind: "module", path: suffix };
      return this.#origin(declaration.initializer, frame, path, suffix);
    }
    if (ts.isParameter(declaration)) {
      const value = frame.parameters.get(declaration);
      if (value && "expression" in value) {
        return this.#origin(value.expression, value.frame, path, suffix);
      }
      if (value) return { ...value, path: [...value.path, ...suffix] };
    }
  }

  #origin(
    initial: ts.Expression,
    frame: Frame,
    seen = new Set<ts.Node>(),
    suffix: readonly string[] = [],
  ): Origin | undefined {
    const expression = unwrap(initial);
    if (
      ts.isPropertyAccessExpression(expression) ||
      ts.isElementAccessExpression(expression)
    ) {
      const key = memberKey(expression, this.#checker) ?? "[]";
      return this.#origin(expression.expression, frame, seen, [key, ...suffix]);
    }
    if (ts.isIdentifier(expression)) {
      return this.#declarationOrigin(
        symbolAt(this.#checker, expression)?.valueDeclaration,
        frame,
        seen,
        suffix,
      );
    }
    if (ts.isObjectLiteralExpression(expression) && suffix.length) {
      const [key, ...rest] = suffix;
      for (const property of [...expression.properties].reverse()) {
        if (ts.isSpreadAssignment(property)) {
          const value = this.#origin(property.expression, frame, seen, suffix);
          if (value) return value;
        } else if (
          (ts.isPropertyAssignment(property) ||
            ts.isShorthandPropertyAssignment(property)) &&
          (ts.isIdentifier(property.name) ||
            ts.isStringLiteralLike(property.name)) &&
          property.name.text === key
        ) {
          return ts.isPropertyAssignment(property)
            ? this.#origin(property.initializer, frame, seen, rest)
            : this.#declarationOrigin(
              this.#checker.getShorthandAssignmentValueSymbol(property)
                ?.valueDeclaration,
              frame,
              seen,
              rest,
            );
        }
      }
    }
    if (ts.isCallExpression(expression)) {
      const callee = unwrap(expression.expression);
      if (
        ts.isPropertyAccessExpression(callee) ||
        ts.isElementAccessExpression(callee)
      ) {
        const member = this.#symbols.libraryMember(
          symbolAt(this.#checker, callee),
        );
        if (member && selectedRow.has(member.split(".")[1])) {
          return this.#origin(callee.expression, frame, seen, [
            "[]",
            ...suffix,
          ]);
        }
      }
      const helper = bodyOf(this.#checker, expression.expression);
      if (helper && !seen.has(helper)) {
        const next = new Set(seen).add(helper);
        const helperFrame = this.#helperFrame(
          helper,
          expression.arguments,
          frame,
        );
        if (!ts.isBlock(helper.body)) {
          return this.#origin(helper.body, helperFrame, next, suffix);
        }
        let result: Origin | undefined;
        const visit = (node: ts.Node): void => {
          if (isBody(node)) return;
          if (ts.isReturnStatement(node) && node.expression) {
            result ??= this.#origin(node.expression, helperFrame, next, suffix);
          }
          ts.forEachChild(node, visit);
        };
        visit(helper.body);
        return result;
      }
    }
    if (ts.isConditionalExpression(expression)) {
      return this.#origin(expression.whenTrue, frame, seen, suffix) ??
        this.#origin(expression.whenFalse, frame, seen, suffix);
    }
  }

  #helperFrame(
    body: Body,
    args: readonly ts.Expression[],
    caller: Frame,
  ): Frame {
    const parameters = new Map(caller.parameters);
    body.parameters.forEach((parameter, index) => {
      if (args[index]) {
        parameters.set(parameter, { expression: args[index], frame: caller });
      }
    });
    return { parameters };
  }

  #patternBody(expression: ts.Expression): Body | undefined {
    const value = resolveValue(this.#checker, expression);
    if (
      ts.isCallExpression(value) && this.#symbols.callName(value) === "pattern"
    ) {
      return this.#roots.find((root) => root.call === value)?.body;
    }
  }

  #collectPassedFields(): void {
    const bind = (
      body: Body,
      name: string,
      origin: Origin | undefined,
    ): void => {
      if (origin?.kind !== "state" || !origin.path.length) return;
      const fields = this.#passed.get(body) ?? new Set<string>();
      fields.add(name);
      this.#passed.set(body, fields);
    };
    const frameAt = (node: ts.Node): Frame => {
      for (let parent = node.parent; parent; parent = parent.parent) {
        const root = this.#roots.find((root) => root.body === parent);
        if (root) return this.#rootFrame(root);
      }
      return { parameters: new Map() };
    };
    for (const call of this.#calls) {
      const body = this.#patternBody(call.expression);
      const input = call.arguments[0];
      if (!body || !input) continue;
      const frame = frameAt(call);
      for (
        const property of this.#checker.getTypeAtLocation(input).getProperties()
      ) {
        bind(
          body,
          property.name,
          this.#origin(input, frame, new Set(), [property.name]),
        );
      }
    }
    for (const element of this.#elements) {
      if (ts.isJsxNamespacedName(element.tagName)) continue;
      const body = this.#patternBody(element.tagName);
      if (!body) continue;
      const frame = frameAt(element);
      for (const attribute of element.attributes.properties) {
        if (ts.isJsxSpreadAttribute(attribute)) {
          for (
            const property of this.#checker.getTypeAtLocation(
              attribute.expression,
            ).getProperties()
          ) {
            bind(
              body,
              property.name,
              this.#origin(attribute.expression, frame, new Set(), [
                property.name,
              ]),
            );
          }
        } else if (
          ts.isIdentifier(attribute.name) && attribute.initializer &&
          ts.isJsxExpression(attribute.initializer) &&
          attribute.initializer.expression
        ) {
          bind(
            body,
            attribute.name.text,
            this.#origin(attribute.initializer.expression, frame),
          );
        }
      }
    }

    for (const call of this.#calls) {
      const target = resolveValue(this.#checker, call.expression);
      const handler = ts.isCallExpression(target) &&
        this.#roots.find((root) =>
          root.kind === "handler" && root.call === target
        );
      if (!handler || !call.arguments[0]) continue;
      const frame = frameAt(call);
      for (
        const property of this.#checker.getTypeAtLocation(call.arguments[0])
          .getProperties()
      ) {
        const origin = this.#origin(call.arguments[0], frame, new Set(), [
          property.name,
        ]);
        if (origin?.path.length && origin.passed?.has(origin.path[0])) {
          bind(handler.body, property.name, origin);
        }
      }
    }
  }

  #scan(
    body: Body,
    frame: Frame,
    kind: Root["kind"],
    active: Set<Body>,
    from?: ts.Node,
  ): void {
    if (active.has(body)) return;
    const path = new Set(active).add(body);
    const visit = (node: ts.Node): void => {
      if (isBody(node)) {
        if (this.#roots.some((root) => root.body === node)) return;
        if (ts.isFunctionDeclaration(node)) return;
        if (this.#isEventBinding(node)) return;
        return;
      }
      const target = writtenTarget(node);
      if (target) this.#write(target, node, frame, kind, from);
      if (ts.isCallExpression(node)) {
        this.#callWrites(node, frame, kind, path, from);
      }
      ts.forEachChild(node, visit);
    };
    visit(body.body);
  }

  #isEventBinding(body: Body): boolean {
    const parent = body.parent;
    return ts.isJsxExpression(parent) && ts.isJsxAttribute(parent.parent) &&
      this.#symbols.isJsxEvent(parent.parent);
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
    target: ts.Expression,
    node: ts.Node,
    frame: Frame,
    kind: Root["kind"],
    from?: ts.Node,
  ): void {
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
          const origin = this.#declarationOrigin(
            binding?.valueDeclaration,
            frame,
            new Set(),
            [],
          );
          this.#checkWrite(origin, element.name, node, kind, from);
        } else if (ts.isExpression(element)) {
          this.#write(element, node, frame, kind, from);
        }
      }
      return;
    }
    const origin = this.#origin(target, frame);
    if (
      ts.isPropertyAccessExpression(target) ||
      ts.isElementAccessExpression(target)
    ) {
      const receiver = this.#checker.getTypeAtLocation(target.expression);
      this.#checkIssuer(symbolAt(this.#checker, target), target);
      if (
        memberKey(target, this.#checker) === "length" && this.#array(receiver)
      ) {
        this.#report(
          target,
          "LANG-37",
          "An array length is not an assignable field.",
          "For a local array, use `items.splice(newLength)`; for stored rows, remove occurrences by reference.",
        );
      } else if (
        ts.isElementAccessExpression(target) && origin?.kind === "state" &&
        this.#isCollection(receiver)
      ) {
        this.#report(
          target,
          "LANG-37",
          "Assigning a collection index rewrites membership.",
          "Update a row's typed field or change membership with `rows.remove(row)` and `rows.push(row)`.",
        );
      }
    }
    if (ts.isIdentifier(target) && origin?.kind === "state") {
      this.#report(
        target,
        "LANG-36",
        "An assignment to a destructured or copied field changes only the local binding.",
        "Write through the typed row, as in `state.field = value`, or use `field.set(value)`.",
      );
      return;
    }
    this.#checkWrite(origin, target, node, kind, from);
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
    origin: Origin | undefined,
    target: ts.Node,
    node: ts.Node,
    kind: Root["kind"],
    from?: ts.Node,
  ): void {
    if (origin?.kind === "module") {
      this.#report(
        target,
        "LANG-35",
        "A write cannot change module-level state.",
        "Move the mutable value into a scoped field such as `PerSpace<Value>`.",
      );
    } else if (origin?.kind === "context") {
      this.#report(
        target,
        "LANG-33",
        "Runtime context is read-only.",
        "Copy a context value to a function-local binding for local computation.",
      );
    } else if (
      (origin?.kind === "state" || origin?.kind === "event") &&
      kind === "pattern"
    ) {
      this.#report(
        from ?? node,
        "LANG-46",
        "A derived value reaches a write to pattern data.",
        "Move the write into a synchronous `handler<Event, State>(body)` and return its bound verb.",
      );
    } else if (
      origin?.kind === "state" && origin.path.length === 1 &&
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
    kind: Root["kind"],
    active: Set<Body>,
    from?: ts.Node,
  ): void {
    const target = resolveValue(this.#checker, node.expression);
    if (
      this.#symbols.callName(node) === "handler" ||
      this.#symbols.callName(node) === "pattern"
    ) return;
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
    if (
      method &&
      (ts.isPropertyAccessExpression(target) ||
        ts.isElementAccessExpression(target))
    ) {
      const key = method.split(".")[1];
      if (
        [
          "map",
          "flatMap",
          "filter",
          "find",
          "findLast",
          "some",
          "every",
          "forEach",
          "sort",
          "toSorted",
          "reduce",
          "reduceRight",
          "replace",
          "replaceAll",
        ].includes(key)
      ) {
        const callbackArg =
          node.arguments[key === "replace" || key === "replaceAll" ? 1 : 0];
        const callback = callbackArg && bodyOf(this.#checker, callbackArg);
        if (callback) {
          const parameters = new Map(frame.parameters);
          const origin = this.#origin(target.expression, frame);
          const parameter = callback
            .parameters[key === "reduce" || key === "reduceRight" ? 1 : 0];
          if (
            origin && parameter &&
            this.#array(this.#checker.getTypeAtLocation(target.expression))
          ) {
            parameters.set(parameter, {
              ...origin,
              path: [...origin.path, "[]"],
            });
          }
          this.#scan(
            callback,
            { parameters },
            key === "replace" || key === "replaceAll" ? "pattern" : kind,
            active,
            from ?? node,
          );
        }
      }
    }

    if (method === "ObjectConstructor.assign" && node.arguments[0]) {
      const [receiver, ...patches] = node.arguments;
      const origin = this.#origin(receiver, frame);
      const row = this.#checker.getTypeAtLocation(receiver);
      if (origin?.kind === "state" || origin?.kind === "event") {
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
            if (origin.kind === "state") {
              this.#checkWrite(
                { ...origin, path: [...origin.path, field.name] },
                patch,
                node,
                kind,
                from,
              );
            }
          }
        }
      }
      this.#checkWrite(origin, receiver, node, kind, from);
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
    const key = memberKey(target, this.#checker);
    if (!key || !mutators.has(key)) return;
    const receiver = this.#checker.getTypeAtLocation(target.expression);
    const writable = this.#symbols.isType(receiver, "Writable") &&
      key === "set";
    if (!method && !writable && !this.#isCollection(receiver)) return;
    const origin = this.#origin(target.expression, frame);
    if (
      bulk.has(key) && origin?.kind === "state" && this.#isCollection(receiver)
    ) {
      this.#report(
        node,
        "LANG-37",
        "This operation rewrites stored collection order or membership in bulk.",
        "Use `rows.toSorted(compare)` for a view, or move and remove rows by reference in a handler.",
      );
    }
    if (writable && kind === "handler") return;
    this.#checkWrite(origin, target, node, kind, from);
  }

  #checkKept(initializer: ts.Expression, frame: Frame): void {
    const source = this.#origin(initializer, frame);
    if (source?.kind === "state") {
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
        const origin = this.#origin(node, local);
        if (
          origin?.kind === "context" ||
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
