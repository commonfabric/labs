/** Describes the checked aggregate inputs accepted by the portable row plan. */

import ts from "typescript";

type Shape =
  | { type: "boolean" | "integer" | "string" }
  | { type: "record"; fields: EventFields }
  | { type: "array"; items: Shape };

export type EventFields = Record<string, { required: boolean; shape: Shape }>;

export function isEventRecord(checker: ts.TypeChecker, type: ts.Type): boolean {
  if (type.isIntersection()) {
    return type.types.every((member) => isEventRecord(checker, member));
  }
  return Boolean(type.flags & ts.TypeFlags.Object) &&
    !checker.isArrayType(type) && !checker.isTupleType(type);
}

export function eventFields(
  checker: ts.TypeChecker,
  input: ts.Type,
  origin: ts.Node,
  refuse: (node: ts.Node, message: string) => never,
): EventFields {
  const unsupported = () =>
    refuse(
      origin,
      "Use closed event records and arrays of String, Integer, or Boolean values",
    );
  let remaining = 4_096;
  const shape = (type: ts.Type, depth: number): Shape => {
    if (depth > 6 || remaining-- === 0) return unsupported();
    if (type === checker.getStringType()) return { type: "string" };
    if (type === checker.getNumberType()) return { type: "integer" };
    if (type === checker.getBooleanType()) return { type: "boolean" };
    if (checker.isArrayType(type)) {
      const [item] = checker.getTypeArguments(type as ts.TypeReference);
      return { type: "array", items: shape(item, depth + 1) };
    }
    return { type: "record", fields: fields(type, depth) };
  };
  const fields = (type: ts.Type, depth: number): EventFields => {
    const properties = checker.getPropertiesOfType(type);
    if (
      !isEventRecord(checker, type) || depth >= 6 ||
      properties.length > 32 ||
      type.getCallSignatures().length || type.getConstructSignatures().length ||
      checker.getIndexInfosOfType(type).length
    ) return unsupported();
    return Object.fromEntries(properties.map((property) => {
      const key = property.getName();
      if (
        !key || new TextEncoder().encode(key).length > 128 ||
        ["__proto__", "constructor", "prototype"].includes(key)
      ) return unsupported();
      const required = !(property.flags & ts.SymbolFlags.Optional);
      const declared = checker.getTypeOfSymbolAtLocation(property, origin);
      const value = declared;
      // Exclude only undefined. Other unions retain their author's declared shape.
      const variants = !required && value.isUnion()
        ? value.types.filter((part) => !(part.flags & ts.TypeFlags.Undefined))
        : [value];
      const actual = variants.length === 1
        ? variants[0]
        : variants.length === 2 &&
            variants.every((part) => part.flags & ts.TypeFlags.BooleanLiteral)
        ? checker.getBooleanType()
        : unsupported();
      return [key, { required, shape: shape(actual, depth + 1) }];
    }));
  };
  return fields(input, 0);
}
