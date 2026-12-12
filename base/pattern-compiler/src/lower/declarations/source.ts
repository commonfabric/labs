/** Source queries for declaration lowering, including erased authoring types. */

import ts from "typescript";

import { dirname, relative } from "@std/path/posix";

import { utf8Compare } from "@commonfabric/text/utf8";

import { bodyOf, symbolAt, type Symbols } from "../../check/symbols.ts";

export interface SourceType {
  readonly type: ts.Type;
  readonly node: ts.Node;
}

export interface Property extends SourceType {
  readonly name: string;
  readonly symbol: ts.Symbol;
  readonly optional: boolean;
}

/** Assigns a logical entry name and resolves imports from its fixed directory. */
export function moduleIdentity(
  entry: ts.SourceFile,
  file: ts.SourceFile,
): string {
  if (entry === file) return "entry";
  return "./" +
    relative(
      dirname(entry.fileName.replaceAll("\\", "/")),
      file.fileName.replaceAll("\\", "/"),
    );
}

export function authoredModules(program: ts.Program, checker: ts.TypeChecker) {
  const files = new Set<ts.SourceFile>();
  const visit = (file: ts.SourceFile) => {
    if (file.isDeclarationFile || files.has(file)) return;
    files.add(file);
    for (const statement of file.statements) {
      if (
        !ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)
      ) continue;
      const specifier = statement.moduleSpecifier;
      if (
        !specifier || !ts.isStringLiteral(specifier) ||
        !specifier.text.startsWith(".")
      ) continue;
      for (
        const declaration
          of checker.getSymbolAtLocation(specifier)?.declarations ?? []
      ) {
        if (ts.isSourceFile(declaration)) visit(declaration);
      }
    }
  };
  for (const name of program.getRootFileNames()) {
    const file = program.getSourceFile(name);
    if (file) visit(file);
  }
  return [...files];
}

/** Finds the source declaration behind mapped, inherited, and transient properties. */
export function propertyNode(symbol: ts.Symbol, fallback: ts.Node): ts.Node {
  const declaration = symbol.valueDeclaration ?? symbol.declarations?.[0];
  if (!declaration) return fallback;
  if (ts.isPropertySignature(declaration) || ts.isParameter(declaration)) {
    return declaration.type ?? declaration;
  }
  if (ts.isPropertyAssignment(declaration)) return declaration.initializer;
  return declaration;
}

/** Locates the policy syntax behind an inferred output expression. */
export function outputPolicyNode(
  checker: ts.TypeChecker,
  node: ts.Node,
  seen = new Set<ts.Node>(),
): ts.Node {
  if (seen.has(node)) return node;
  seen.add(node);
  if (ts.isAsExpression(node) || ts.isTypeAssertionExpression(node)) {
    return node.type;
  }
  if (ts.isParenthesizedExpression(node) || ts.isSatisfiesExpression(node)) {
    return outputPolicyNode(checker, node.expression, seen);
  }
  const symbol = ts.isShorthandPropertyAssignment(node)
    ? checker.getShorthandAssignmentValueSymbol(node)
    : ts.isIdentifier(node) || ts.isPropertyAccessExpression(node) ||
        ts.isElementAccessExpression(node)
    ? symbolAt(checker, node)
    : undefined;
  const declaration = symbol?.valueDeclaration;
  if (declaration && ts.isVariableDeclaration(declaration)) {
    return declaration.type ??
      (declaration.initializer
        ? outputPolicyNode(checker, declaration.initializer, seen)
        : declaration);
  }
  if (
    declaration && ts.isBindingElement(declaration) &&
    ts.isObjectBindingPattern(declaration.parent) &&
    !declaration.dotDotDotToken
  ) {
    const key = declaration.propertyName ?? declaration.name;
    if (
      ts.isIdentifier(key) || ts.isStringLiteralLike(key) ||
      ts.isNumericLiteral(key)
    ) {
      const property = checker.getTypeAtLocation(declaration.parent)
        .getProperty(key.text);
      if (property) return propertyNode(property, node);
    }
  }
  return symbol ? propertyNode(symbol, node) : node;
}

/** Returns authored properties in the order used to allocate local record slots. */
export function properties(source: SourceType, symbols: Symbols): Property[] {
  return source.type.getProperties().filter((symbol) => {
    const declaration = symbol.valueDeclaration ?? symbol.declarations?.[0];
    const name = declaration && "name" in declaration
      ? declaration.name as ts.DeclarationName
      : undefined;
    if (name && ts.isComputedPropertyName(name)) {
      return !symbols.isAuthoringDeclaration(declaration) &&
        !symbols.isNamed(symbolAt(symbols.checker, name.expression), "UI");
    }
    return symbol.name !== "__ct_cfc__" ||
      !symbols.isAuthoringDeclaration(declaration);
  }).map((symbol) => {
    const type = symbols.checker.getTypeOfSymbol(symbol);
    return {
      symbol,
      name: symbol.name,
      node: symbols.isAuthoringDeclaration(symbol.declarations?.[0]) ||
          symbol.declarations?.some((declaration) =>
            symbols.isLibraryDeclaration(declaration)
          )
        ? source.node
        : propertyNode(symbol, source.node),
      type,
      optional: !!(symbol.flags & ts.SymbolFlags.Optional) ||
        alternatives(type).some((part) =>
          !!(part.flags & ts.TypeFlags.Undefined)
        ),
    };
  }).sort((left, right) => utf8Compare(left.name, right.name));
}

export function alternatives(type: ts.Type): readonly ts.Type[] {
  return type.isUnion() ? type.types : [type];
}

/** Reads the payload of an authoring brand by the declaration that owns it. */
export function brand(
  type: ts.Type,
  name: string,
  symbols: Symbols,
): ts.Type | undefined {
  for (const property of type.getProperties()) {
    const declaration = property.declarations?.find(ts.isPropertySignature);
    if (!declaration || !symbols.isAuthoringDeclaration(declaration)) continue;
    const key = declaration.name;
    if (
      ts.isComputedPropertyName(key) && ts.isIdentifier(key.expression) &&
        key.expression.text === name ||
      ts.isIdentifier(key) && key.text === name
    ) {
      return symbols.checker.getNonNullableType(
        symbols.checker.getTypeOfSymbol(property),
      );
    }
  }
}

/** Returns a resolved property's type with either kind of absence removed. */
export function member(type: ts.Type, name: string, checker: ts.TypeChecker) {
  const property = type.getProperty(name);
  return property &&
    checker.getNonNullableType(checker.getTypeOfSymbol(property));
}

/** Finds the element of an array through wrappers and intersections. */
export function arrayElement(
  type: ts.Type,
  checker: ts.TypeChecker,
): ts.Type | undefined {
  if (checker.isArrayType(type) || checker.isTupleType(type)) {
    return checker.getIndexTypeOfType(type, ts.IndexKind.Number);
  }
  if (type.isIntersection()) {
    for (const part of type.types) {
      const element = arrayElement(part, checker);
      if (element) return element;
    }
  }
}

export function typeArguments(
  type: ts.Type,
  checker: ts.TypeChecker,
): readonly ts.Type[] {
  if (type.aliasTypeArguments?.length) return type.aliasTypeArguments;
  if (
    type.flags & ts.TypeFlags.Object &&
    (type as ts.ObjectType).objectFlags & ts.ObjectFlags.Reference
  ) {
    return checker.getTypeArguments(type as ts.TypeReference);
  }
  return [];
}

/** Returns the name of a binding, or undefined for an expression with no binding. */
export function bindingName(node: ts.Node): string | undefined {
  const declaration = bindingDeclaration(node);
  if (
    declaration && ts.isVariableDeclaration(declaration) &&
    ts.isIdentifier(declaration.name)
  ) {
    return declaration.name.text;
  }
  if (declaration && ts.isExportAssignment(declaration)) return "default";
}

/** Resolves the declaration containing a call wrapped in type-only syntax. */
export function bindingDeclaration(node: ts.Node): ts.Node | undefined {
  let current = node;
  while (
    ts.isParenthesizedExpression(current.parent) ||
    ts.isSatisfiesExpression(current.parent) ||
    ts.isAsExpression(current.parent)
  ) {
    current = current.parent;
  }
  return current.parent;
}

/** Spells a property segment without ambiguity at dots or backslashes. */
export function segment(name: string): string {
  return name.replaceAll("\\", "\\\\").replaceAll(".", "\\.");
}

/** Extracts the exact value of a TypeScript bigint literal. */
export function bigintLiteral(type: ts.Type): bigint | undefined {
  if (!(type.flags & ts.TypeFlags.BigIntLiteral)) return undefined;
  const value = (type as ts.BigIntLiteralType).value;
  return BigInt(value.base10Value) * (value.negative ? -1n : 1n);
}

/** Resolves the factory's event contract even when the body ignores its event. */
export function handlerEventSource(
  checker: ts.TypeChecker,
  call: ts.CallExpression,
) {
  const annotated = call.typeArguments?.[0];
  if (annotated) {
    return { node: annotated, type: checker.getTypeFromTypeNode(annotated) };
  }
  const body = call.arguments[0] && bodyOf(checker, call.arguments[0]);
  const event = body?.parameters[0];
  return event && { node: event, type: checker.getTypeAtLocation(event) };
}
