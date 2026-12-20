/** TypeScript boundary checks for values decoded by the fixture oracle. */

import ts from "typescript";

import { isObjectNotArray } from "@commonfabric/js-values/types";

/** Finds a pinned JSON parser call and resolves its declared result type. */
export function jsonBoundaryType(
  call: ts.CallExpression,
  program: ts.Program,
  target: ts.Symbol | undefined,
): ts.Type | undefined {
  if (
    target?.name !== "parse" ||
    !target.declarations?.some(({ parent }) =>
      ts.isInterfaceDeclaration(parent) && parent.name.text === "JSON" &&
      program.isSourceFileDefaultLibrary(parent.getSourceFile())
    )
  ) return;
  const checker = program.getTypeChecker();

  let expression: ts.Expression = call;
  while (ts.isParenthesizedExpression(expression.parent)) {
    expression = expression.parent;
  }
  const parent = expression.parent;
  if (
    ts.isAsExpression(parent) || ts.isTypeAssertionExpression(parent) ||
    ts.isSatisfiesExpression(parent)
  ) {
    return checker.getTypeFromTypeNode(parent.type);
  }
  const type = checker.getContextualType(expression);
  if (!type || type.flags & ts.TypeFlags.Any) {
    throw new TypeError("JSON.parse requires a declared boundary type");
  }
  return type;
}

/** Checks JSON data against a resolved type, including recursive records. */
function matches(
  value: unknown,
  type: ts.Type,
  checker: ts.TypeChecker,
  at: ts.Node,
): boolean {
  const { flags } = type;
  if (flags & ts.TypeFlags.Any) return false;
  if (flags & ts.TypeFlags.Unknown) return true;
  const scalar = value === null
    ? checker.getNullType()
    : typeof value === "string"
    ? checker.getStringLiteralType(value)
    : typeof value === "number"
    ? checker.getNumberLiteralType(value)
    : typeof value === "boolean"
    ? (value ? checker.getTrueType() : checker.getFalseType())
    : undefined;
  if (scalar) return checker.isTypeAssignableTo(scalar, type);
  if (type.isUnion()) {
    return type.types.some((part) => matches(value, part, checker, at));
  }
  if (type.isIntersection()) {
    return type.types.every((part) => matches(value, part, checker, at));
  }
  if (flags & ts.TypeFlags.NonPrimitive) {
    return typeof value === "object" && value !== null;
  }
  if (checker.isTupleType(type)) {
    const { target } = type as ts.TupleTypeReference;
    const args = checker.getTypeArguments(type as ts.TypeReference);
    if (!Array.isArray(value) || value.length < target.minLength) return false;
    const rest = target.elementFlags.findIndex((flag) =>
      (flag & ts.ElementFlags.Rest) !== 0
    );
    if (rest === -1 && value.length > args.length) return false;
    return value.every((item, index) => {
      const trailing = rest === -1 ? 0 : args.length - rest - 1;
      const slot = rest === -1 || index < rest
        ? index
        : index >= value.length - trailing
        ? args.length - (value.length - index)
        : rest;
      return matches(item, args[slot], checker, at);
    });
  }
  if (checker.isArrayType(type)) {
    const [element] = checker.getTypeArguments(type as ts.TypeReference);
    return Array.isArray(value) &&
      value.every((item) => matches(item, element, checker, at));
  }
  if (!(flags & ts.TypeFlags.Object) || !isObjectNotArray(value)) {
    return false;
  }
  if (type.getCallSignatures().length || type.getConstructSignatures().length) {
    return false;
  }
  const fieldsMatch = type.getProperties().every((property) => {
    if (!Object.hasOwn(value, property.name)) {
      return (property.flags & ts.SymbolFlags.Optional) !== 0;
    }
    return matches(
      value[property.name],
      checker.getTypeOfSymbolAtLocation(property, at),
      checker,
      at,
    );
  });
  if (!fieldsMatch) return false;
  return checker.getIndexInfosOfType(type).every((
    { keyType, type: itemType },
  ) =>
    Object.entries(value).every(([key, item]) => {
      const isIndexed = keyType.flags & ts.TypeFlags.Number
        ? String(Number(key)) === key
        : checker.isTypeAssignableTo(
          checker.getStringLiteralType(key),
          keyType,
        );
      return !isIndexed || matches(item, itemType, checker, at);
    })
  );
}

/** Parses once and faults before a malformed value can reach authored code. */
export function decodeBoundary(
  value: string,
  type: ts.Type,
  checker: ts.TypeChecker,
  call: ts.CallExpression,
): unknown {
  const { line, character } = call.getSourceFile()
    .getLineAndCharacterOfPosition(call.getStart());
  const location = `${call.getSourceFile().fileName}:${line + 1}:${
    character + 1
  }`;
  const decoded: unknown = JSON.parse(value);
  if (!matches(decoded, type, checker, call)) {
    throw new TypeError(
      `JSON.parse at ${location}: value does not match ${
        checker.typeToString(type)
      }`,
    );
  }
  return decoded;
}
