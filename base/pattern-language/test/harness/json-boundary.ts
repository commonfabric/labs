/** Typed JSON boundaries of the fixture oracle. */

import ts from "typescript";

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { utf8Compare } from "@commonfabric/text/utf8";

/** Reports whether a call's target is a method of the pinned `JSON` object. */
export function isJsonMethod(
  name: "parse" | "stringify",
  program: ts.Program,
  target: ts.Symbol | undefined,
): boolean {
  return target?.name === name &&
    (target.declarations?.some(({ parent }) =>
      ts.isInterfaceDeclaration(parent) && parent.name.text === "JSON" &&
      program.isSourceFileDefaultLibrary(parent.getSourceFile())
    ) ?? false);
}

/** Finds a pinned JSON parser call and resolves its declared result type. */
export function jsonBoundaryType(
  call: ts.CallExpression,
  program: ts.Program,
  target: ts.Symbol | undefined,
): ts.Type | undefined {
  if (!isJsonMethod("parse", program, target)) return;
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

/** Copies a value that matches a type, without the fields it does not declare. */
function declared(
  value: unknown,
  type: ts.Type,
  checker: ts.TypeChecker,
  at: ts.Node,
): unknown {
  if (type.isUnion()) {
    const part = type.types.find((part) => matches(value, part, checker, at));
    return part ? declared(value, part, checker, at) : value;
  }
  if (Array.isArray(value)) {
    const args = checker.getTypeArguments(type as ts.TypeReference);
    return value.map((item, index) => {
      const slot = checker.isTupleType(type) ? args[index] : args[0];
      return slot ? declared(item, slot, checker, at) : item;
    });
  }
  if (
    !isObjectNotArray(value) || !(type.flags & ts.TypeFlags.Object) ||
    checker.getIndexInfosOfType(type).length > 0
  ) return value;
  const fields = value as Record<string, unknown>;
  return Object.fromEntries(
    type.getProperties()
      .filter(({ name }) => Object.hasOwn(fields, name))
      .map((property) => [
        property.name,
        declared(
          fields[property.name],
          checker.getTypeOfSymbolAtLocation(property, at),
          checker,
          at,
        ),
      ]),
  );
}

/** Copies a value with the fields of each record in the order of their names. */
function ordered(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(ordered);
  if (!isObjectNotArray(value)) return value;
  return Object.fromEntries(
    Object.entries(value)
      .sort(([a], [b]) => utf8Compare(a, b))
      .map(([name, field]) => [name, ordered(field)]),
  );
}

/** Writes JSON text as the engine does, which keeps no order of insertion. */
export function encodeBoundary(value: unknown): string {
  return JSON.stringify(ordered(value));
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
  return declared(decoded, type, checker, call);
}
