/** Checks executable syntax, closed calls, and the pinned library surface. */

import ts from "typescript";

import type { Report } from "./diagnostic.ts";
import type { SchemaChecks } from "./schema.ts";
import {
  type Body,
  bodyOf,
  boundType,
  containingBody,
  isAssignment,
  isBody,
  memberKey,
  resolveValue,
  signatureTypeBindings,
  symbolAt,
  type Symbols,
  unwrap,
} from "./symbols.ts";

const library = new Map<string, ReadonlySet<string>>(
  Object.entries({
    String:
      "length at charAt charCodeAt codePointAt slice substring indexOf lastIndexOf includes startsWith endsWith trim trimStart trimEnd toLowerCase toUpperCase padStart padEnd repeat concat split replace replaceAll match matchAll search normalize",
    Number: "toFixed toString",
    NumberConstructor:
      "isFinite isInteger isNaN isSafeInteger parseFloat parseInt",
    BigIntConstructor: "asIntN",
    Math:
      "abs ceil floor round trunc sign min max sqrt pow hypot log log2 log10 exp",
    RegExp: "test exec",
    Array:
      "length at push pop shift unshift splice sort reverse fill slice concat includes indexOf lastIndexOf find findLast findIndex findLastIndex some every filter map flatMap flat reduce reduceRight forEach join toSorted toReversed toSpliced with entries keys values",
    ReadonlyArray:
      "length at slice concat includes indexOf lastIndexOf find findLast findIndex findLastIndex some every filter map flatMap flat reduce reduceRight forEach join toSorted toReversed toSpliced with entries keys values",
    ArrayConstructor: "from",
    ObjectConstructor: "assign keys values entries",
    Map: "get set has delete size entries keys values",
    Set: "add has delete size entries keys values",
    JSON: "parse stringify",
  }).map(([name, members]) => [name, new Set(members.split(" "))]),
);

const globals = new Set(["Number", "String", "Boolean", "BigInt"]);
const constructors = new Set(["Error", "Map", "Set", "RegExp"]);
const hostExcluded = new Map([
  [
    "eval",
    "Decode the input into a tagged union and dispatch with a typed `switch (command.kind)`.",
  ],
  [
    "Function",
    "Declare a typed helper, such as `function apply(row: Row): Result { return project(row); }`.",
  ],
  [
    "Proxy",
    "Project the source into a typed record, such as `const view: Summary = { title: row.title }`.",
  ],
  [
    "Reflect",
    "Read a declared field directly, as in `row.title`, or dispatch over known keys with a typed switch.",
  ],
  [
    "globalThis",
    "Pass the required value as a typed pattern input, or read `context.viewer` or `context.utcDay`.",
  ],
]);
const prototypeKeys = new Set(["__proto__", "constructor", "prototype"]);

// Match the property names in the core regular-expression parser.
const stringProperties = new Set([
  "Basic_Emoji",
  "Emoji_Keycap_Sequence",
  "RGI_Emoji_Modifier_Sequence",
  "RGI_Emoji_Flag_Sequence",
  "RGI_Emoji_Tag_Sequence",
  "RGI_Emoji_ZWJ_Sequence",
  "RGI_Emoji",
]);
const regexpProperties = new Set([
  "ASCII",
  "ASCII_Hex_Digit",
  "AHex",
  "Any",
  "White_Space",
  "space",
]);
const timers = new Set([
  "setTimeout",
  "clearTimeout",
  "setInterval",
  "clearInterval",
  "queueMicrotask",
  "requestAnimationFrame",
  "cancelAnimationFrame",
]);
const bitwise = new Set([
  ts.SyntaxKind.AmpersandToken,
  ts.SyntaxKind.BarToken,
  ts.SyntaxKind.CaretToken,
  ts.SyntaxKind.LessThanLessThanToken,
  ts.SyntaxKind.GreaterThanGreaterThanToken,
  ts.SyntaxKind.GreaterThanGreaterThanGreaterThanToken,
  ts.SyntaxKind.AmpersandEqualsToken,
  ts.SyntaxKind.BarEqualsToken,
  ts.SyntaxKind.CaretEqualsToken,
  ts.SyntaxKind.LessThanLessThanEqualsToken,
  ts.SyntaxKind.GreaterThanGreaterThanEqualsToken,
  ts.SyntaxKind.GreaterThanGreaterThanGreaterThanEqualsToken,
]);

const functionRewrite =
  "Use an interface for data and a function such as `function read(row: Row): Value { return row.value; }`.";
const clockRewrite =
  "Use `context.time` or `context.random()` in a handler, and `context.utcDay` for a derived date.";
const asyncRewrite =
  "Enqueue an effect from a synchronous handler and declare its response as a later typed event.";
const typeRewrite =
  "Declare the value's type, validate decoded data, and narrow with a type guard before using it.";
const memberRewrites: Readonly<Record<string, string>> = {
  "String.localeCompare":
    "Compare strings using `a < b ? -1 : a > b ? 1 : 0` in a typed comparator.",
  "String.toLocaleLowerCase":
    "Use `text.toLowerCase()` for pinned case conversion.",
  "String.toLocaleUpperCase":
    "Use `text.toUpperCase()` for pinned case conversion.",
  "String.substr":
    "Use `text.slice(start, start + length)` with a normalized nonnegative start.",
  "Number.toLocaleString":
    "Use `String(value)` or `value.toFixed(digits)` for deterministic text.",
  "Number.toPrecision":
    "Use `value.toFixed(fractionDigits)` when the number of decimal places is fixed.",
  "Number.toExponential":
    "Use `String(value)` and store the unformatted number in the output record.",
  "RegExp.lastIndex":
    "Use `text.search(regexp)` for the first match position or iterate over `text.matchAll(regexp)`.",
  "ObjectConstructor.setPrototypeOf":
    "Build a typed record with explicit fields, as in `const result: Row = { title: source.title }`.",
  "ObjectConstructor.getPrototypeOf":
    "Use a typed discriminant such as `row.kind` to distinguish record variants.",
  "ObjectConstructor.defineProperty":
    "Declare the field in `interface Row` and initialize it in a record literal or assign it directly in a handler.",
  "ObjectConstructor.hasOwn":
    "Use `Object.keys(row).includes(key)` on a record with known fields.",
  "Array.copyWithin":
    "For local arrays, copy the range with `items.slice(start, end)` and splice it at the destination.",
};
const principalRewrite =
  "Keep the `Principal` opaque, compare it with `===`, or look up a readable display field by principal.";

/** Concrete helper arguments and the call that supplies them. */
interface Instantiation {
  /** Type arguments visible inside the helper. */
  readonly bindings: ReadonlyMap<ts.Symbol, ts.Type>;

  /** Location of a violation that depends on these arguments. */
  readonly call: ts.CallExpression;
}

export class LanguageChecks {
  readonly #symbols: Symbols;
  readonly #schema: SchemaChecks;
  readonly #report: Report;
  readonly #checker: ts.TypeChecker;
  readonly #authored: ReadonlySet<ts.SourceFile>;

  constructor(
    symbols: Symbols,
    schema: SchemaChecks,
    report: Report,
    authored: ReadonlySet<ts.SourceFile>,
  ) {
    this.#symbols = symbols;
    this.#checker = symbols.checker;
    this.#schema = schema;
    this.#report = report;
    this.#authored = authored;
  }

  visit(node: ts.Node): void {
    switch (node.kind) {
      case ts.SyntaxKind.AnyKeyword:
        this.#report(
          node,
          "LANG-69",
          "`any` has no static value layout.",
          typeRewrite,
        );
        break;
      case ts.SyntaxKind.NonNullExpression:
        this.#report(
          node,
          "LANG-69",
          "A non-null assertion does not prove the value is present.",
          typeRewrite,
        );
        break;
      case ts.SyntaxKind.AwaitKeyword:
      case ts.SyntaxKind.AwaitExpression:
      case ts.SyntaxKind.AsyncKeyword:
        this.#report(
          node,
          "LANG-41",
          "Pattern functions and handlers are synchronous.",
          asyncRewrite,
        );
        break;
      case ts.SyntaxKind.TryStatement:
        this.#report(
          node,
          "LANG-40",
          "`try`, `catch`, and `finally` are outside the language.",
          "Check the failure condition in an `if` and refuse with `throw new Error(reason)`.",
        );
        break;
      case ts.SyntaxKind.ThisKeyword:
      case ts.SyntaxKind.SuperKeyword:
      case ts.SyntaxKind.ClassDeclaration:
      case ts.SyntaxKind.ClassExpression:
      case ts.SyntaxKind.GetAccessor:
      case ts.SyntaxKind.SetAccessor:
        this.#report(
          node,
          "LANG-35",
          "Classes, accessors, and receiver-dependent code are outside the language.",
          functionRewrite,
        );
        break;
      case ts.SyntaxKind.YieldExpression:
        this.#report(
          node,
          "LANG-35",
          "Generators are outside the language.",
          "Build a typed array in a synchronous function and return it.",
        );
        break;
      case ts.SyntaxKind.OmittedExpression:
        this.#report(
          node,
          "LANG-9",
          "An array literal cannot contain a hole.",
          "Use an explicit `undefined` element and include `undefined` in the element type.",
        );
        break;
      case ts.SyntaxKind.DeleteExpression:
        this.#report(
          node,
          "LANG-17",
          "Deleting a property is outside the language.",
          "Declare an optional field and assign `undefined` to clear it.",
        );
        break;
      case ts.SyntaxKind.MetaProperty:
      case ts.SyntaxKind.WithStatement:
      case ts.SyntaxKind.DebuggerStatement:
      case ts.SyntaxKind.EnumDeclaration:
      case ts.SyntaxKind.ModuleDeclaration:
      case ts.SyntaxKind.ImportEqualsDeclaration:
      case ts.SyntaxKind.ForInStatement:
      case ts.SyntaxKind.LabeledStatement:
        this.#report(
          node,
          "LANG-35",
          "This declaration or statement is outside the language.",
          "Use typed records, functions, and explicit control flow such as `for (const key of Object.keys(record))`.",
        );
        break;
      case ts.SyntaxKind.NullKeyword:
        if (!ts.isLiteralTypeNode(node.parent) && !containingBody(node)) {
          this.#report(
            node,
            "LANG-96",
            "`null` values are confined to function-local computation and decoding.",
            "Use `undefined` for a module-level absent value.",
          );
        }
        break;
    }

    if (
      ts.isTypeReferenceNode(node) && !symbolAt(this.#checker, node.typeName)
    ) {
      this.#report(
        node.typeName,
        "LANG-69",
        "The named type does not resolve.",
        "Import the declared type or describe the value with a concrete interface.",
      );
    }
    if (ts.isThrowStatement(node) && node.expression) {
      const value = unwrap(node.expression);
      if (
        !ts.isNewExpression(value) || !this.#isGlobal(value.expression, "Error")
      ) {
        this.#report(
          node,
          "LANG-40",
          "A refusal throws a newly constructed `Error`.",
          "Write `throw new Error(reason)` with a typed string reason.",
        );
      }
    }
    if (isBody(node) && "asteriskToken" in node && node.asteriskToken) {
      this.#report(
        node.asteriskToken,
        "LANG-35",
        "Generators are outside the language.",
        "Return a typed array from a synchronous function.",
      );
    }
    if (ts.isCallExpression(node) || ts.isNewExpression(node)) this.#call(node);
    if (
      ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)
    ) this.#member(node);
    if (ts.isAsExpression(node) || ts.isTypeAssertionExpression(node)) {
      this.#assertion(node);
    }
    if (ts.isBinaryExpression(node)) this.#binary(node);
    if (ts.isIdentifier(node)) this.#identifier(node);
    if (ts.isRegularExpressionLiteral(node)) {
      const end = node.text.lastIndexOf("/");
      this.#regexp(node, node.text.slice(1, end), node.text.slice(end + 1));
    }
    if (
      ts.isVariableDeclarationList(node) && !containingBody(node) &&
      !(node.flags & ts.NodeFlags.Const)
    ) {
      this.#report(
        node,
        "LANG-35",
        "Module-level state must be constant.",
        "Use a scoped field, such as `count: PerSpace<Default<number, 0>>`, for mutable state.",
      );
    }
    if (
      ts.isPrefixUnaryExpression(node) &&
      node.operator === ts.SyntaxKind.TildeToken &&
      this.#numeric(this.#checker.getTypeAtLocation(node.operand)).has("number")
    ) {
      this.#report(
        node,
        "LANG-68",
        "Bitwise operators on `number` are outside the language.",
        "Convert explicitly with `BigInt(n)` and use 64-bit integer operations.",
      );
    }
    if (
      ts.isComputedPropertyName(node) &&
      !this.#constantKey(node.expression, true)
    ) {
      this.#report(
        node,
        "LANG-9",
        "Record field names must be known at compile time.",
        "Use a constant field name or a function-local `Map<Key, Value>`.",
      );
    }
    if (
      ts.isPropertyAssignment(node) &&
      (ts.isIdentifier(node.name) || ts.isStringLiteral(node.name)) &&
      node.name.text === "__proto__"
    ) {
      this.#report(
        node.name,
        "LANG-70",
        "A prototype-changing object initializer is outside the language.",
        "Use a plain record literal with ordinary fields.",
      );
    }
    if (
      ts.isComputedPropertyName(node) &&
      ts.isObjectLiteralExpression(node.parent.parent)
    ) {
      const key = this.#checker.getTypeAtLocation(node.expression);
      if (key.isStringLiteral() && key.value === "__proto__") {
        this.#report(
          node,
          "LANG-70",
          "A computed prototype key is outside the language.",
          "Use a plain record literal with ordinary fields.",
        );
      }
    }
    if (ts.isJsxAttribute(node) && ts.isIdentifier(node.name)) {
      if (node.name.text === "key" && this.#jsxIdentityKey(node)) {
        this.#report(
          node,
          "LANG-53",
          "JSX list identity is assigned from the row.",
          "Map stored rows to elements and omit the `key` attribute.",
        );
      }
      this.#jsxEvent(node);
    }
    if (ts.isSwitchStatement(node)) this.#switch(node);
    if (
      ts.isTemplateSpan(node) &&
      this.#principal(this.#checker.getTypeAtLocation(node.expression))
    ) {
      this.#report(
        node.expression,
        "LANG-81",
        "A principal cannot be interpolated as text.",
        principalRewrite,
      );
    }
  }

  #jsxIdentityKey(node: ts.JsxAttribute): boolean {
    const element = node.parent.parent;
    const tag = element.tagName;
    if (
      ts.isJsxNamespacedName(tag) ||
      ts.isIdentifier(tag) && /^[a-z]|-/u.test(tag.text)
    ) {
      return true;
    }
    // A component's declared props can include an ordinary input named `key`.
    const props = this.#checker.getResolvedSignature(element)?.parameters[0];
    return !props || !this.#checker.getTypeOfSymbolAtLocation(props, element)
      .getProperty("key");
  }

  #principal(type: ts.Type): boolean {
    return this.#symbols.isType(type, "Principal") ||
      this.#principalBrand(type);
  }

  #principalBrand(type: ts.Type): boolean {
    const symbol = this.#symbols.authoringSymbol("Principal");
    if (!symbol) return false;
    const principal = this.#checker.getDeclaredTypeOfSymbol(symbol);
    return !!(type.flags & ts.TypeFlags.Object) &&
      this.#checker.isTypeAssignableTo(type, principal);
  }

  #identifier(node: ts.Identifier): void {
    const parent = node.parent;
    if (
      (ts.isPropertyAccessExpression(parent) && parent.name === node) ||
      (ts.isPropertyAssignment(parent) && parent.name === node) ||
      ts.isImportSpecifier(parent) || ts.isExportSpecifier(parent)
    ) return;
    const symbol = symbolAt(this.#checker, node);
    if (
      !this.#symbols.librarySymbol(symbol) &&
      !(symbol?.name === "globalThis" && !symbol.declarations?.length)
    ) return;
    const rewrite = hostExcluded.get(symbol!.name);
    if (rewrite) {
      this.#report(
        node,
        "LANG-70",
        `The host capability \`${
          symbol!.name
        }\` is outside the closed language.`,
        rewrite,
      );
    } else if (timers.has(symbol!.name)) {
      this.#report(
        node,
        "LANG-47",
        "Host timers are outside the language.",
        clockRewrite,
      );
    } else if (symbol!.name === "Promise") {
      this.#report(
        node,
        "LANG-41",
        "Promises are outside the synchronous language.",
        asyncRewrite,
      );
    }
  }

  #isGlobal(expression: ts.Expression, name: string): boolean {
    const symbol = symbolAt(
      this.#checker,
      resolveValue(this.#checker, expression),
    );
    return symbol?.name === name && this.#symbols.librarySymbol(symbol);
  }

  #call(node: ts.CallExpression | ts.NewExpression): void {
    const target = resolveValue(this.#checker, node.expression);
    if (target.kind === ts.SyntaxKind.ImportKeyword) {
      this.#report(
        target,
        "LANG-70",
        "Dynamic imports are outside the closed call graph.",
        "Import a typed helper statically or pass a `PatternRef<Input, Output>`.",
      );
      return;
    }
    const symbol = symbolAt(this.#checker, target);
    const legacy = this.#symbols.legacyWrapper(symbol);
    if (legacy) {
      this.#report(
        node,
        "LANG-45",
        `The legacy \`${legacy}()\` wrapper is outside the compiled-row language.`,
        "Keep the typed helper body and call the helper directly, or write the derived expression inline.",
      );
      return;
    }
    const name = this.#symbols.libraryMember(symbol);
    const global = this.#symbols.librarySymbol(symbol)
      ? symbol!.name
      : undefined;
    const args = node.arguments ?? [];
    if (
      global &&
      (hostExcluded.has(global) || timers.has(global) || global === "Promise")
    ) return;
    if (ts.isNewExpression(node) && global === "Date" && !args.length) {
      this.#report(
        node,
        "LANG-47",
        "`new Date()` reads the host clock.",
        clockRewrite,
      );
      return;
    }
    if (global === "RegExp") {
      const value = args[0] && this.#constantString(args[0]);
      const flags = args[1] ? this.#constantString(args[1]) : "";
      if (value === undefined || flags === undefined) {
        this.#report(
          node,
          "LANG-70",
          "`RegExp` requires a constant pattern and flags.",
          "Use a regular expression literal such as `/^[a-z]+$/u`.",
        );
      } else this.#regexp(node, value, flags);
      return;
    }
    if (name) {
      this.#restrictedCallTypes(node, target, name);
      this.#libraryCall(node, name, args);
      return;
    }
    if (
      global && (ts.isNewExpression(node) ? constructors : globals).has(global)
    ) {
      this.#restrictedCallTypes(node, target, global);
      return;
    }
    if (ts.isNewExpression(node)) {
      this.#report(
        node,
        "LANG-35",
        "This constructor is outside the language.",
        "Construct a typed record, array, or function-local `Map<Key, Value>`.",
      );
      return;
    }
    const declaration = this.#checker.getResolvedSignature(node)?.declaration;
    const body = bodyOf(this.#checker, target);
    if (body) this.#instantiateHelper(node, body, undefined, new Set());
    if (
      this.#symbols.isAuthoringDeclaration(declaration) ||
      (ts.isCallExpression(target) &&
        this.#symbols.callName(target) === "handler") ||
      (declaration && isBody(declaration) &&
        this.#authored.has(declaration.getSourceFile())) ||
      (body && this.#authored.has(body.getSourceFile())) ||
      this.#allowedCallable(target)
    ) return;

    if (
      (ts.isPropertyAccessExpression(target) ||
        ts.isElementAccessExpression(target)) &&
      this.#principal(this.#checker.getTypeAtLocation(target.expression))
    ) {
      this.#report(
        target,
        "LANG-81",
        "A principal has no readable text or callable members.",
        principalRewrite,
      );
      return;
    }
    this.#report(
      node.expression,
      "LANG-70",
      "The call target is outside the closed pattern call graph.",
      "Call a declared helper, an admitted library operation, or a typed query, verb, or pattern reference.",
    );
  }

  /** Rechecks library operations whose operand types depend on a helper call. */
  #instantiateHelper(
    call: ts.CallExpression,
    body: Body,
    outer: Instantiation | undefined,
    active: Set<Body>,
  ): void {
    if (active.has(body) || !this.#authored.has(body.getSourceFile())) return;
    const signature = this.#checker.getResolvedSignature(call);
    const bindings = signatureTypeBindings(
      this.#checker,
      signature,
      outer?.bindings ?? new Map(),
    );
    if (!bindings.size) return;
    const instantiation = { bindings, call: outer?.call ?? call };
    active.add(body);
    const visit = (node: ts.Node): void => {
      if (ts.isCallExpression(node) || ts.isNewExpression(node)) {
        const target = resolveValue(this.#checker, node.expression);
        const symbol = symbolAt(this.#checker, target);
        const name = this.#symbols.libraryMember(symbol) ??
          (this.#symbols.librarySymbol(symbol) ? symbol?.name : undefined);
        if (name) this.#restrictedCallTypes(node, target, name, instantiation);
        else if (ts.isCallExpression(node)) {
          const helper = bodyOf(this.#checker, target);
          if (helper) {
            this.#instantiateHelper(node, helper, instantiation, active);
          }
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(body.body);
    active.delete(body);
  }

  /** Applies operand restrictions to a library call in its current type bindings. */
  #restrictedCallTypes(
    node: ts.CallExpression | ts.NewExpression,
    target: ts.Expression,
    name: string,
    instantiation?: Instantiation,
  ): void {
    const bindings = instantiation?.bindings;
    const report = (operand: ts.Expression, message: string, rewrite: string) =>
      this.#report(instantiation?.call ?? operand, "LANG-81", message, rewrite);
    const opaque = (type: ts.Type, operand: ts.Expression) =>
      this.#opaque(type, operand, new Set(), bindings) &&
      (!instantiation || !this.#opaque(type, operand, new Set()));
    if (
      (name === "Array.join" || name === "ReadonlyArray.join") &&
      (ts.isPropertyAccessExpression(target) ||
        ts.isElementAccessExpression(target))
    ) {
      const array = target.expression;
      const type = this.#checker.getTypeAtLocation(array);
      const receiver = bindings ? boundType(type, bindings) : type;
      const element = this.#checker.getIndexTypeOfType(
        receiver,
        ts.IndexKind.Number,
      );
      const original = this.#checker.getIndexTypeOfType(
        type,
        ts.IndexKind.Number,
      );
      if (
        element && this.#opaque(element, array, new Set(), bindings) &&
        (!instantiation || !original ||
          !this.#opaque(original, array, new Set()))
      ) {
        report(
          array,
          "`join()` cannot convert principals, vectors, or references to text.",
          "Project readable strings first, as in `rows.map((row) => row.title).join(', ')`.",
        );
      }
    }
    const operand = node.arguments?.[0];
    if (!operand) return;
    const type = this.#checker.getTypeAtLocation(operand);
    if (name === "JSON.stringify" && opaque(type, operand)) {
      report(
        operand,
        "JSON cannot serialize a principal or a reference, including inside a record or array.",
        "Project the data to a reference-free record such as `{ title: row.title }` before serializing it.",
      );
    } else if ((ts.isNewExpression(node) ? constructors : globals).has(name)) {
      const concrete = bindings ? boundType(type, bindings) : type;
      if (
        this.#principal(concrete) && (!instantiation || !this.#principal(type))
      ) {
        report(
          operand,
          "A principal cannot be converted to a primitive.",
          principalRewrite,
        );
      }
    }
  }

  #allowedCallable(target: ts.Expression): boolean {
    const type = this.#checker.getTypeAtLocation(target);
    if (
      this.#symbols.isType(type, "PatternRef") ||
      this.#symbols.isType(type, "Verb")
    ) return true;
    const property = symbolAt(this.#checker, target)?.declarations?.some(
      ts.isPropertySignature,
    );
    return type.getCallSignatures().some((signature) => {
      const declaration = signature.declaration;
      if (
        !declaration || !ts.isFunctionTypeNode(declaration) ||
        (!property && !ts.isPropertySignature(declaration.parent))
      ) return false;
      const result = this.#checker.getReturnTypeOfSignature(signature);
      return this.#checker.isArrayType(result) ||
        this.#checker.isTupleType(result);
    });
  }

  #libraryCall(
    node: ts.CallExpression | ts.NewExpression,
    name: string,
    args: readonly ts.Expression[],
  ): void {
    const [owner, member] = name.split(".");
    if (!library.get(owner)?.has(member)) return;
    if (name === "ObjectConstructor.assign") {
      for (const patch of args.slice(1)) {
        if (this.#excludedPatchKeys(patch, new Set())) {
          this.#report(
            patch,
            "LANG-19",
            "An `Object.assign()` patch requires static fields and cannot name prototype keys.",
            "Project the permitted fields explicitly, as in `Object.assign(row, { title: patch.title })`.",
          );
        }
      }
    }
    if (owner === "NumberConstructor" && member.startsWith("is")) {
      const type = args.length === 1 &&
        this.#checker.getTypeAtLocation(args[0]);
      const parts = type ? (type.isUnion() ? type.types : [type]) : [];
      const isNumberPart = (part: ts.Type): boolean =>
        !!(part.flags & ts.TypeFlags.NumberLike) ||
        (part.isIntersection() &&
          part.types.some((item) => !!(item.flags & ts.TypeFlags.NumberLike)));
      if (
        !parts.some(isNumberPart) ||
        parts.some((part) =>
          !isNumberPart(part) && !(part.flags & ts.TypeFlags.Undefined)
        )
      ) {
        this.#report(
          node,
          "LANG-118",
          "A number predicate requires one number or optional number.",
          "Pass a value typed `number` or `number | undefined`.",
        );
      }
    }
    if (name === "NumberConstructor.parseInt" && args.length < 2) {
      this.#report(
        node,
        "LANG-68",
        "`Number.parseInt()` requires an explicit radix.",
        "Pass the radix, as in `Number.parseInt(text, 10)`.",
      );
    }
    if (
      name === "BigIntConstructor.asIntN" &&
      (!args[0] || !this.#numberConstant(args[0], 64))
    ) {
      this.#report(
        node,
        "LANG-67",
        "`BigInt.asIntN()` requires the language's 64-bit width.",
        "Use `BigInt.asIntN(64, value)`.",
      );
    }
    if (
      member === "flat" && args[0] &&
      !this.#checker.getTypeAtLocation(args[0]).isNumberLiteral()
    ) {
      this.#report(
        args[0],
        "LANG-70",
        "`flat()` requires a constant depth.",
        "Pass a constant depth such as `rows.flat(1)`.",
      );
    }
    if (name === "JSON.parse") {
      const parent = node.parent;
      const context = ts.isCallExpression(node) &&
        this.#checker.getContextualType(node);
      const declared = !!context && !(context.flags & ts.TypeFlags.Any) ||
        ts.isAsExpression(parent) || ts.isTypeAssertionExpression(parent) ||
        ts.isSatisfiesExpression(parent);
      if (!declared || args.length !== 1) {
        this.#report(
          node,
          "LANG-21",
          "`JSON.parse()` requires a declared boundary type and no reviver.",
          "Decode at the boundary with `const data: External = JSON.parse(text)`, then map it to stored types.",
        );
      }
    }
    if (name === "JSON.stringify") {
      if (args.length !== 1) {
        this.#report(
          node,
          "LANG-21",
          "`JSON.stringify()` takes one typed value.",
          "Project a typed record and call `JSON.stringify(record)` without a replacer.",
        );
      }
    }
  }

  #excludedPatchKeys(
    initial: ts.Expression,
    seen: Set<ts.Expression>,
  ): boolean {
    const patch = resolveValue(this.#checker, initial);
    if (seen.has(patch)) return false;
    seen.add(patch);
    if (ts.isObjectLiteralExpression(patch)) {
      return patch.properties.some((property) =>
        ts.isSpreadAssignment(property)
          ? this.#excludedPatchKeys(property.expression, seen)
          : ts.isComputedPropertyName(property.name) ||
            (ts.isIdentifier(property.name) ||
                ts.isStringLiteralLike(property.name)) &&
              prototypeKeys.has(property.name.text)
      );
    }
    if (ts.isConditionalExpression(patch)) {
      return this.#excludedPatchKeys(patch.whenTrue, seen) ||
        this.#excludedPatchKeys(patch.whenFalse, seen);
    }
    const type = this.#checker.getTypeAtLocation(patch);
    return (type.isUnion() ? type.types : [type]).some((part) =>
      !!(part.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown)) ||
      !!this.#checker.getIndexTypeOfType(part, ts.IndexKind.String) ||
      part.getProperties().some((field) =>
        prototypeKeys.has(field.name) ||
        field.declarations?.some((declaration) =>
          !!ts.getNameOfDeclaration(declaration) &&
          ts.isComputedPropertyName(ts.getNameOfDeclaration(declaration)!)
        )
      )
    );
  }

  #opaque(
    type: ts.Type,
    node: ts.Node,
    seen: Set<ts.Type>,
    bindings?: ReadonlyMap<ts.Symbol, ts.Type>,
  ): boolean {
    if (bindings) type = boundType(type, bindings);
    if (
      this.#principal(type) || this.#schema.isRow(type) ||
      ["PatternRef", "Writable", "Verb", "Members", "InstanceRef", "Vector"]
        .some((
          name,
        ) => this.#symbols.isType(type, name))
    ) return true;
    if (seen.has(type)) return false;
    seen.add(type);
    if (type.isUnionOrIntersection()) {
      return type.types.some((part) =>
        this.#opaque(part, node, seen, bindings)
      );
    }
    if (!(type.flags & ts.TypeFlags.Object)) return false;
    const element = this.#checker.getIndexTypeOfType(type, ts.IndexKind.Number);
    if (element && this.#opaque(element, node, seen, bindings)) return true;
    return type.getProperties().some((property) =>
      this.#opaque(
        this.#checker.getTypeOfSymbolAtLocation(property, node),
        node,
        seen,
        bindings,
      )
    );
  }

  #member(
    node: ts.PropertyAccessExpression | ts.ElementAccessExpression,
  ): void {
    const checker = this.#checker;
    const receiver = checker.getTypeAtLocation(node.expression);
    const key = memberKey(node, checker);
    if (this.#principal(receiver)) {
      this.#report(
        node,
        "LANG-81",
        "A principal's representation is opaque.",
        principalRewrite,
      );
      return;
    }
    if (
      ts.isElementAccessExpression(node) &&
      !this.#constantKey(node.argumentExpression) &&
      !this.#indexable(receiver)
    ) {
      this.#report(
        node.argumentExpression,
        "LANG-9",
        "Record field names must be known at compile time.",
        "Use a constant field name or a function-local `Map<Key, Value>`.",
      );
    }
    if (
      ts.isElementAccessExpression(node) &&
      this.#symbols.isType(receiver, "Vector")
    ) {
      this.#report(
        node,
        "LANG-82",
        "Vector components are opaque.",
        "Use the vector with `nearest(rows, vector, options)`.",
      );
    }
    if (
      node.questionDotToken && receiver.isUnion() &&
      receiver.types.some((part) => part.flags & ts.TypeFlags.Undefined) &&
      receiver.types.some((part) => {
        const property = key === undefined ? undefined : part.getProperty(key);
        return property &&
          this.#includesUndefined(
            checker.getTypeOfSymbolAtLocation(property, node),
          );
      })
    ) {
      this.#report(
        node,
        "LANG-18",
        "This read conflates an absent row with an absent field.",
        "Narrow the row with `if (row !== undefined)` before reading its optional field.",
      );
    }

    const symbol = symbolAt(checker, node);
    const resolved = this.#symbols.libraryMember(symbol);
    if (!resolved) return;
    if (resolved === "DateConstructor.now" || resolved === "Math.random") {
      this.#report(
        node,
        "LANG-47",
        `\`${
          resolved.replace("Constructor", "")
        }()\` uses host time or randomness.`,
        clockRewrite,
      );
      return;
    }
    const [owner, member] = resolved.split(".");
    if (!library.get(owner)?.has(member)) {
      this.#report(
        node,
        "PLAN-63",
        `The standard library does not support \`${member}\` on \`${
          owner.replace("Constructor", "")
        }\`.`,
        memberRewrites[resolved] ??
          `Express \`${member}()\` in a typed helper using supported operations on \`${
            owner.replace("Constructor", "")
          }\`.`,
      );
    }
  }

  #indexable(type: ts.Type): boolean {
    return !!(type.flags & ts.TypeFlags.StringLike) ||
      this.#checker.isArrayType(type) ||
      this.#checker.isTupleType(type) ||
      (type.isIntersection() &&
        type.types.some((part) => this.#indexable(part)));
  }

  #constantKey(expression: ts.Expression, allowSymbol = false): boolean {
    const type = this.#checker.getTypeAtLocation(expression);
    return type.isStringLiteral() || type.isNumberLiteral() ||
      (allowSymbol && !!(type.flags & ts.TypeFlags.UniqueESSymbol));
  }

  #constantString(expression: ts.Expression): string | undefined {
    const literal = resolveValue(this.#checker, expression);
    return ts.isStringLiteralLike(literal) ? literal.text : undefined;
  }

  #numberConstant(node: ts.Expression, value: number): boolean {
    const type = this.#checker.getTypeAtLocation(node);
    return type.isNumberLiteral() && type.value === value;
  }

  #includesUndefined(type: ts.Type): boolean {
    return !!(type.flags & ts.TypeFlags.Undefined) ||
      (type.isUnion() &&
        type.types.some((part) => this.#includesUndefined(part)));
  }

  #assertion(node: ts.AsExpression | ts.TypeAssertion): void {
    const source = this.#checker.getTypeAtLocation(node.expression);
    const target = this.#checker.getTypeFromTypeNode(node.type);
    if (
      ts.isTypeReferenceNode(node.type) &&
      ts.isIdentifier(node.type.typeName) && node.type.typeName.text === "const"
    ) return;
    if (this.#principal(target) && !this.#principal(source)) {
      this.#report(
        node,
        "LANG-81",
        "A cast cannot mint a principal.",
        principalRewrite,
      );
      return;
    }
    if (
      this.#opaque(target, node, new Set()) &&
      !this.#opaque(source, node, new Set())
    ) {
      this.#report(
        node,
        "LANG-10",
        "A cast cannot mint a reference.",
        "Obtain the reference from a typed input or a lookup over stored rows.",
      );
      return;
    }
    if (ts.isCallExpression(unwrap(node.expression))) {
      const call = unwrap(node.expression) as ts.CallExpression;
      if (
        this.#symbols.libraryMember(
          symbolAt(this.#checker, resolveValue(this.#checker, call.expression)),
        ) === "JSON.parse"
      ) return;
    }
    if (
      source.flags & ts.TypeFlags.Any ||
      !this.#checker.isTypeAssignableTo(source, target)
    ) {
      this.#report(
        node,
        "LANG-69",
        "The source type does not prove this assertion.",
        typeRewrite,
      );
    }
  }

  #numeric(type: ts.Type): Set<string> {
    const kinds = new Set<string>();
    const add = (part: ts.Type): void => {
      if (part.flags & ts.TypeFlags.NumberLike) kinds.add("number");
      if (part.flags & ts.TypeFlags.BigIntLike) kinds.add("bigint");
      if (part.isUnionOrIntersection()) part.types.forEach(add);
    };
    add(type);
    return kinds;
  }

  #binary(node: ts.BinaryExpression): void {
    const op = node.operatorToken.kind;
    const left = this.#checker.getTypeAtLocation(node.left);
    const right = this.#checker.getTypeAtLocation(node.right);
    if (
      (op === ts.SyntaxKind.PlusToken ||
        op === ts.SyntaxKind.PlusEqualsToken) &&
      (this.#principal(left) || this.#principal(right))
    ) {
      this.#report(
        node,
        "LANG-81",
        "A principal cannot be concatenated or converted to text.",
        principalRewrite,
      );
    }
    const arithmeticOrComparison = op >= ts.SyntaxKind.LessThanToken &&
        op <= ts.SyntaxKind.CaretToken ||
      bitwise.has(op) ||
      (isAssignment(node) && op !== ts.SyntaxKind.EqualsToken &&
        op < ts.SyntaxKind.BarBarEqualsToken);
    if (!arithmeticOrComparison) return;
    const a = this.#numeric(left);
    const b = this.#numeric(right);
    if (a.size && b.size && new Set([...a, ...b]).size > 1) {
      const operand = a.has("bigint") ? node.right : node.left;
      const hint =
        ts.isNumericLiteral(operand) && /^\d+$/u.test(operand.text) &&
          BigInt(operand.text) <= 9223372036854775807n
          ? `Use ${operand.text}n for a bigint literal.`
          : "Convert explicitly with `Number(value)` or `BigInt(value)` before combining operands.";
      this.#report(
        node.operatorToken,
        "LANG-68",
        "An operation cannot mix `number` and `bigint`.",
        hint,
      );
    } else if (bitwise.has(op) && (a.has("number") || b.has("number"))) {
      this.#report(
        node.operatorToken,
        "LANG-68",
        "Bitwise operators on `number` are outside the language.",
        "Convert the values to `bigint` before using bitwise operators.",
      );
    }
  }

  #regexp(node: ts.Node, source: string, flags: string): void {
    const sets = flags.includes("v");
    let depth = 0;
    let unsupportedProperty = false;
    let excluded = /[^gimsuv]/u.test(flags) || (sets && flags.includes("u")) ||
      new Set(flags).size !== flags.length;
    for (let index = 0; index < source.length; index++) {
      const char = source[index];
      if (char === "\\") {
        const next = source[++index];
        if (!depth && next !== undefined && /[1-9k]/u.test(next)) {
          excluded = true;
        }
        if (
          (next === "p" || next === "P") &&
          (sets || flags.includes("u") || source[index + 1] === "{")
        ) {
          const end = source.indexOf("}", index + 2);
          const property = source.slice(index + 2, end);
          if (
            (!sets && !flags.includes("u")) || source[index + 1] !== "{" ||
            end < 0 ||
            !(regexpProperties.has(property) ||
              (sets && next === "p" && stringProperties.has(property))) ||
            (!sets && next === "P" && flags.includes("i"))
          ) unsupportedProperty = true;
          if (end >= 0) index = end;
        }
      } else if (char === "[" && (sets || !depth)) depth++;
      else if (char === "]" && depth) depth--;
      else if (
        !depth && char === "(" && source[index + 1] === "?" &&
        !source.startsWith("(?:", index) &&
        !(source[index + 2] === "<" && source[index + 3] !== "=" &&
          source[index + 3] !== "!")
      ) excluded = true;
    }
    if (unsupportedProperty) {
      this.#report(
        node,
        "CORE-88",
        "This Unicode property escape is outside the pinned regular expression dialect.",
        "Use `ASCII`, `ASCII_Hex_Digit` (`AHex`), `Any`, or `White_Space` (`space`) with `u` or `v`. Use `v` for emoji sequences.",
      );
      return;
    }
    if (!excluded) {
      try {
        new RegExp(source, flags);
      } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        excluded = true;
      }
    }
    if (excluded) {
      this.#report(
        node,
        "CORE-88",
        "This regular expression uses an unsupported flag, backreference, lookaround, or group form.",
        "Use a literal with flags `gimsu` or `gimsv` and regular groups, or split the test into typed string comparisons.",
      );
    }
  }

  #jsxEvent(node: ts.JsxAttribute): void {
    if (
      !this.#symbols.isJsxEvent(node) ||
      !node.initializer || !ts.isJsxExpression(node.initializer) ||
      !node.initializer.expression
    ) return;
    const expression = node.initializer.expression;
    const type = this.#checker.getTypeAtLocation(expression);
    if (
      !type.isUnion() && !type.getCallSignatures().length &&
      !this.#symbols.isType(type, "Writable")
    ) {
      this.#report(
        expression,
        "LANG-56",
        "The JSX event does not resolve to a typed binding.",
        "Bind a verb, as in `onClick={submit(state)}`, or pass a writable field reference.",
      );
    }
  }

  #switch(node: ts.SwitchStatement): void {
    if (node.caseBlock.clauses.some(ts.isDefaultClause)) return;
    const type = this.#checker.getTypeAtLocation(node.expression);
    if (!type.isUnion() || !type.types.every((part) => part.isLiteral())) {
      return;
    }
    const cases = new Set(node.caseBlock.clauses.flatMap((clause) => {
      if (!ts.isCaseClause(clause)) return [];
      const value = this.#checker.getTypeAtLocation(clause.expression);
      return value.isLiteral() ? [value.value] : [];
    }));
    if (type.types.some((part) => part.isLiteral() && !cases.has(part.value))) {
      this.#report(
        node.expression,
        "LANG-72",
        "The switch does not cover every member of the tag's type.",
        "Add a typed `case` for each remaining tag, or an explicit `default`.",
      );
    }
  }
}
