/** Describes the checked aggregate inputs accepted by the portable row plan. */

import ts from "typescript";

type Shape =
  | { type: "boolean" | "integer" | "string"; nullable?: true }
  | { type: "record"; fields: EventFields }
  | { type: "array"; items: Shape }
  | { type: "tagged"; tag: string; variants: Record<string, EventFields> };

export type EventFields = Record<string, { required: boolean; shape: Shape }>;

export function isEventRecord(checker: ts.TypeChecker, type: ts.Type): boolean {
  if (type.isIntersection()) {
    return type.types.every((member) => isEventRecord(checker, member));
  }
  return Boolean(type.flags & ts.TypeFlags.Object) &&
    !checker.isArrayType(type) && !checker.isTupleType(type);
}

export function eventDiscriminator(
  checker: ts.TypeChecker,
  members: readonly ts.Type[],
  origin: ts.Node,
) {
  if (
    members.length < 2 || members.length > 8 ||
    !members.every((member) => isEventRecord(checker, member))
  ) return undefined;
  const candidates = checker.getPropertiesOfType(members[0]).flatMap((key) => {
    const name = key.getName();
    const labels = members.map((member) => {
      const field = checker.getPropertyOfType(member, name);
      if (!field || field.flags & ts.SymbolFlags.Optional) return undefined;
      const type = checker.getTypeOfSymbolAtLocation(field, origin);
      return type.isStringLiteral() ? type.value : undefined;
    });
    if (new Set(labels).size !== members.length) return [];
    const cases = labels.flatMap((label, index) =>
      label && new TextEncoder().encode(label).length <= 128
        ? [{ label, member: members[index] }]
        : []
    );
    return cases.length === members.length ? [{ name, cases }] : [];
  });
  return candidates.length === 1 ? candidates[0] : undefined;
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
  const shape = (type: ts.Type, depth: number, optional = false): Shape => {
    if (depth > 6 || remaining-- === 0) return unsupported();
    const parts = type.isUnion() ? type.types : [type];
    const nullable = parts.some((part) => !!(part.flags & ts.TypeFlags.Null));
    const values = parts.filter((part) =>
      !(part.flags & ts.TypeFlags.Null) &&
      !(optional && part.flags & ts.TypeFlags.Undefined)
    );
    const scalar = (type: "boolean" | "integer" | "string"): Shape =>
      nullable ? { type, nullable: true } : { type };
    if (
      values.length === 2 &&
      values.every((part) => part.flags & ts.TypeFlags.BooleanLiteral)
    ) {
      return scalar("boolean");
    }
    if (values.length !== 1) {
      const tag = !nullable && eventDiscriminator(checker, values, origin);
      if (!tag) return unsupported();
      return {
        type: "tagged",
        tag: tag.name,
        variants: Object.fromEntries(
          tag.cases.map((
            { label, member },
          ) => [label, fields(member, depth, tag.name)]),
        ),
      };
    }
    const value = values[0];
    if (value === checker.getStringType()) return scalar("string");
    if (value === checker.getNumberType()) return scalar("integer");
    if (value === checker.getBooleanType()) return scalar("boolean");
    if (nullable) return unsupported();
    if (checker.isArrayType(value)) {
      const [item] = checker.getTypeArguments(value as ts.TypeReference);
      return { type: "array", items: shape(item, depth + 1) };
    }
    return { type: "record", fields: fields(value, depth) };
  };
  const fields = (type: ts.Type, depth: number, tag?: string): EventFields => {
    const properties = checker.getPropertiesOfType(type);
    if (
      !isEventRecord(checker, type) || depth >= 6 ||
      properties.length > 32 ||
      type.getCallSignatures().length || type.getConstructSignatures().length ||
      checker.getIndexInfosOfType(type).length
    ) return unsupported();
    return Object.fromEntries(properties.flatMap((property) => {
      const key = property.getName();
      if (
        !key || new TextEncoder().encode(key).length > 128 ||
        ["__proto__", "constructor", "prototype"].includes(key)
      ) return unsupported();
      if (key === tag) return [];
      const required = !(property.flags & ts.SymbolFlags.Optional);
      const declared = checker.getTypeOfSymbolAtLocation(property, origin);
      return [[key, {
        required,
        shape: shape(declared, depth + 1, !required),
      }]];
    }));
  };
  return fields(input, 0);
}
