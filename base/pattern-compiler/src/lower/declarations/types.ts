/** Canonical plan types and constants for declaration boundaries. */

import ts from "typescript";

import { utf8Compare } from "@commonfabric/text/utf8";

import type { Symbols } from "../../check/symbols.ts";
import type {
  Constant,
  ConstantId,
  FieldType,
  Literal,
  RefKind,
  TypeDef,
  TypeId,
} from "../../plan/schema.ts";
import { canonicalKey } from "./policies.ts";
import {
  alternatives,
  arrayElement,
  bigintLiteral,
  brand,
  properties,
  type SourceType,
  typeArguments,
} from "./source.ts";

export interface TypeContext {
  readonly symbols: Symbols;
  readonly reference: (source: SourceType, path: string) => RefKind | undefined;
  readonly fieldType: (
    source: SourceType,
    path: string,
    optional: boolean,
  ) => FieldType;
  readonly embeddings?: ReadonlySet<string>;
  readonly effectByName: ReadonlyMap<string, number>;
}

/** Records in a union are ordered by a source-level discriminant. */
export interface UnionCase extends SourceType {
  readonly key: string;
}

/**
 * Finds a literal discriminant whose values separate all alternatives.
 * A nested discriminant can separate top-level record alternatives as well.
 */
export function unionCases(
  parts: readonly ts.Type[],
  source: SourceType,
  symbols: Symbols,
): UnionCase[] {
  const checker = symbols.checker;
  const valuesAt = (
    types: readonly ts.Type[],
    active: ReadonlySet<ts.Type>,
  ): string[][] | undefined => {
    if (types.some((type) => active.has(type))) return undefined;
    const values = types.map((type) =>
      alternatives(type).flatMap((part) => {
        if (part.isStringLiteral() || part.isNumberLiteral()) {
          return [canonicalKey(part.value)];
        }
        if (part.flags & ts.TypeFlags.BooleanLiteral) {
          return [checker.typeToString(part)];
        }
        return [];
      }).sort(utf8Compare)
    );
    if (
      values.every((keys, i) =>
        keys.length === alternatives(types[i]).length
      ) &&
      new Set(values.flat()).size === values.flat().length
    ) return values;
    if (
      types.some((type) =>
        !(type.flags & ts.TypeFlags.Object) && !type.isUnionOrIntersection()
      )
    ) return undefined;
    const scope = new Set([...active, ...types]);
    for (
      const key of types[0].getProperties().map((p) => p.name).sort(utf8Compare)
    ) {
      if (key.startsWith("__")) continue;
      const members = types.map((type) => type.getProperty(key));
      if (!members.every((member) => member !== undefined)) continue;
      const found = valuesAt(
        members.map((property) => checker.getTypeOfSymbol(property)),
        scope,
      );
      if (found) return found;
    }
  };
  const values = valuesAt(parts, new Set());
  if (!values) {
    throw new Error(
      `Unsupported stored union \`${
        checker.typeToString(source.type)
      }\`. Declare disjoint literal tags.`,
    );
  }
  return parts.map((type, index) => ({
    ...source,
    type,
    key: values[index].join("|"),
  }))
    .sort((a, b) => utf8Compare(a.key, b.key));
}

/** Interns types and literal values in deterministic traversal order. */
export function typeTables(context: TypeContext) {
  const { symbols } = context;
  const checker = symbols.checker;
  const types: TypeDef[] = [];
  const constants: Constant[] = [];
  const typeIds = new Map<string, TypeId>();
  const constantIds = new Map<string, ConstantId>();
  const active = new Set<ts.Type>();
  const recordFields = new Map<TypeId, ReadonlyMap<string, number>>();
  const records = new Map<string, TypeId>();

  const intern = <T>(
    value: T,
    table: T[],
    ids: Map<string, number>,
  ): number => {
    const key = canonicalKey(value);
    const existing = ids.get(key);
    if (existing !== undefined) return existing;
    const id = table.push(value) - 1;
    ids.set(key, id);
    return id;
  };

  const addType = (value: TypeDef): TypeId => intern(value, types, typeIds);
  const addConstant = (value: Constant): ConstantId =>
    intern(value, constants, constantIds);

  const invalid = (
    type: ts.Type,
    description = "Unsupported stored type",
  ): never => {
    throw new Error(`${description} \`${checker.typeToString(type)}\`.`);
  };

  const setRow = (id: TypeId, fields: ReadonlyMap<number, FieldType>): void => {
    const value: TypeDef = { variant: "Row", fields };
    types[id] = value;
    typeIds.set(canonicalKey(value), id);
  };

  const lower = (
    source: SourceType,
    path: string,
    includeOptional = true,
  ): TypeId => {
    const { type } = source;
    if (active.has(type)) {
      invalid(type, "Recursive stored value requires a row reference for");
    }
    active.add(type);
    try {
      return lowerType(source, path, includeOptional);
    } finally {
      active.delete(type);
    }
  };

  const lowerType = (
    source: SourceType,
    path: string,
    includeOptional: boolean,
  ): TypeId => {
    const { type } = source;
    const parts = alternatives(type);
    if (parts.some((part) => part.flags & ts.TypeFlags.Null)) {
      invalid(
        type,
        "Stored data uses `undefined` for absence. Found `null` in",
      );
    }
    const present = parts.filter((part) =>
      !(part.flags & ts.TypeFlags.Undefined)
    );
    if (!present.length) {
      const unit = addType({ variant: "Unit" });
      return includeOptional
        ? addType({ variant: "Optional", value: unit })
        : unit;
    }
    if (present.length !== parts.length) {
      const value = present.length === 1
        ? lower({ ...source, type: present[0] }, path, false)
        : lowerPresent(
          { ...source, type: symbols.checker.getNonNullableType(type) },
          present,
          path,
        );
      return includeOptional ? addType({ variant: "Optional", value }) : value;
    }
    return lowerPresent(source, present, path);
  };

  const lowerPresent = (
    source: SourceType,
    parts: readonly ts.Type[],
    path: string,
  ): TypeId => {
    const type = parts.length === 1 ? parts[0] : source.type;
    const resolved = { ...source, type };
    const ref = context.reference(resolved, path);
    if (ref) return addType({ variant: "Reference", kind: ref });
    if (type.flags & ts.TypeFlags.Void) return addType({ variant: "Unit" });
    if (type.flags & ts.TypeFlags.Never) {
      invalid(type, "Unresolved or empty stored type");
    }
    if (parts.length > 1) {
      const strings = parts.map((part) =>
        part.isIntersection()
          ? part.types.find((item) => item.isStringLiteral())
          : part
      );
      const stringValues = strings.flatMap((part) =>
        part?.isStringLiteral() ? [part.value] : []
      );
      if (stringValues.length === parts.length) {
        const values = [...new Set(stringValues)].sort(
          utf8Compare,
        );
        return addType({
          variant: "Enum",
          cases: new Map(values.map((value, index) => [index, value])),
        });
      }
      if (parts.every((part) => part.isNumberLiteral())) {
        return addType({ variant: "Number" });
      }
      const representations = parts.map((part) =>
        part.isIntersection() ? part.types : [part]
      );
      for (
        const [base, like, variant] of [
          [ts.TypeFlags.String, ts.TypeFlags.StringLike, "String"],
          [ts.TypeFlags.Number, ts.TypeFlags.NumberLike, "Number"],
          [ts.TypeFlags.BigInt, ts.TypeFlags.BigIntLike, "Int"],
        ] as const
      ) {
        if (
          representations.some((items) =>
            items.some(({ flags }) => flags & base)
          ) &&
          representations.every((items) =>
            items.some(({ flags }) => flags & like)
          )
        ) return addType({ variant });
      }
      if (
        parts.every((part) =>
          part.flags & ts.TypeFlags.BooleanLike ||
          part.isIntersection() &&
            part.types.some((value) => value.flags & ts.TypeFlags.BooleanLike)
        )
      ) {
        return addType({ variant: "Bool" });
      }
      return addType({
        variant: "Union",
        cases: new Map(
          unionCases(parts, resolved, symbols).map((entry, tag) => [
            tag,
            lower(entry, `${path}[${entry.key}]`),
          ]),
        ),
      });
    }

    for (
      const [name, variant] of [
        ["Principal", "Principal"],
        ["Int", "Int"],
        ["Opaque", "Opaque"],
        ["Time", "Time"],
        ["Date", "Date"],
      ] as const
    ) {
      if (symbols.isType(type, name)) return addType({ variant });
    }
    if (symbols.isType(type, "Decimal")) {
      const scale = typeArguments(type, checker)[0];
      if (
        !scale?.isNumberLiteral() || !Number.isInteger(scale.value) ||
        scale.value < 0 || scale.value > 0xffff_ffff
      ) {
        return invalid(type, "Decimal requires a literal scale in");
      }
      return addType({ variant: "Decimal", scale: scale.value });
    }
    const representation = type.isIntersection() ? type.types : [type];
    for (
      const [flags, variant] of [
        [ts.TypeFlags.BooleanLike, "Bool"],
        [ts.TypeFlags.NumberLike, "Number"],
        [ts.TypeFlags.BigIntLike, "Int"],
        [ts.TypeFlags.StringLike, "String"],
      ] as const
    ) {
      if (representation.some((part) => part.flags & flags)) {
        return addType({ variant });
      }
    }

    const bytes = representation.some((part) =>
      part.getSymbol()?.name === "Uint8Array" &&
      symbols.librarySymbol(part.getSymbol())
    );
    if (bytes) return addType({ variant: "Bytes" });
    if (symbols.isType(type, "Vector")) {
      const vector = representation.find((part) =>
        symbols.isType(part, "Vector")
      )!;
      const origin = typeArguments(vector, checker)[0];
      if (!origin?.isStringLiteral()) {
        return invalid(type, "Vector requires a resolved source in");
      }
      if (origin.value === "numbers") {
        return addType({ variant: "Vector", source: { variant: "Numbers" } });
      }
      const sink = context.effectByName.get(origin.value);
      if (sink === undefined) {
        if (context.embeddings?.has(origin.value)) {
          return addType({
            variant: "Vector",
            source: {
              variant: "Embedding",
              sink: origin.value,
              repeatable: true,
            },
          });
        }
        return invalid(type, "Unresolved vector effect source in");
      }
      return addType({
        variant: "Vector",
        source: { variant: "Effect", sink },
      });
    }
    const element = arrayElement(type, checker);
    if (element) {
      // An empty tuple is a valid literal default; its declared field supplies
      // the element type when the literal is encoded.
      return addType({
        variant: "Array",
        element: lower({ ...source, type: element }, `${path}[]`),
      });
    }
    const signatures = type.getCallSignatures();
    if (signatures.length) {
      if (signatures.length !== 1 || signatures[0].typeParameters?.length) {
        return invalid(type);
      }
      const signature = signatures[0];
      return addType({
        variant: "Signature",
        parameters: signature.parameters.map((param, index) =>
          lower({
            type: checker.getTypeOfSymbol(param),
            node: param.valueDeclaration ?? source.node,
          }, `${path}($${index})`)
        ),
        result: lower({
          ...source,
          type: checker.getReturnTypeOfSignature(signature),
        }, `${path}()`),
      });
    }
    if (brand(type, "verb", symbols)) {
      return invalid(type, "Invalid verb event boundary in");
    }
    if (!(type.flags & ts.TypeFlags.Object) && !type.isIntersection()) {
      return invalid(type);
    }
    if (
      representation.some((part) =>
        symbols.librarySymbol(part.getSymbol()) ||
        !!(part.getSymbol()?.flags &&
          part.getSymbol()!.flags & ts.SymbolFlags.Class)
      ) ||
      checker.getIndexInfosOfType(type).length
    ) return invalid(type);
    const named = properties(resolved, symbols);
    const fields = new Map(named.map((field, slot) => [
      slot,
      context.fieldType(field, childPath(path, field.name), field.optional),
    ]));
    const definition: TypeDef = { variant: "Record", fields };
    const names = named.map(({ name }) => name);
    const key = canonicalKey([definition, names]);
    let id = records.get(key);
    if (id === undefined) {
      id = types.push(definition) - 1;
      records.set(key, id);
      recordFields.set(id, new Map(names.map((name, slot) => [name, slot])));
    }
    return id;
  };

  const literal = (
    type: ts.Type,
    id: TypeId,
    shape: ts.Type,
    source: SourceType,
  ): Literal => {
    const target = types[id];
    const wrong = () =>
      invalid(type, `Default is not a portable ${target.variant} literal for`);
    switch (target.variant) {
      case "Unit":
        if (type.flags & (ts.TypeFlags.Undefined | ts.TypeFlags.Void)) {
          return { variant: "Unit" };
        }
        break;
      case "Optional":
        return type.flags & ts.TypeFlags.Undefined ? { variant: "None" } : {
          variant: "Some",
          value: literal(
            type,
            target.value,
            checker.getNonNullableType(shape),
            source,
          ),
        };
      case "Bool":
        if (type.flags & ts.TypeFlags.BooleanLiteral) {
          return {
            variant: "Bool",
            value: checker.typeToString(type) === "true",
          };
        }
        break;
      case "Number":
        if (type.isNumberLiteral() && Number.isFinite(type.value)) {
          return { variant: "Number", value: type.value };
        }
        break;
      case "Int": {
        const value = bigintLiteral(type);
        if (value !== undefined) {
          if (BigInt.asIntN(64, value) === value) {
            return { variant: "Int", value };
          }
        }
        break;
      }
      case "String":
        if (type.isStringLiteral()) {
          return { variant: "String", value: type.value };
        }
        break;
      case "Enum":
        for (const [tag, value] of target.cases) {
          if (type.isStringLiteral() && type.value === value) {
            return { variant: "Enum", tag };
          }
        }
        break;
      case "Array": {
        if (!checker.isTupleType(type)) break;
        const element = arrayElement(shape, checker) ?? shape;
        return {
          variant: "Array",
          elements: typeArguments(type, checker).map((item) =>
            literal(item, target.element, element, source)
          ),
        };
      }
      case "Row":
      case "Record": {
        const fields = properties({
          ...source,
          type: checker.getNonNullableType(shape),
        }, symbols);
        const entries = [...target.fields].flatMap(([slot, field]) => {
          const property = fields[slot];
          const value = property && type.getProperty(property.name);
          if (!value) {
            if (field.optional) return [];
            return wrong();
          }
          if (checker.getTypeOfSymbol(value).flags & ts.TypeFlags.Undefined) {
            if (field.optional) return [];
            return wrong();
          }
          return [{
            field: slot,
            value: literal(
              checker.getTypeOfSymbol(value),
              field.ty,
              property.type,
              property,
            ),
          }];
        });
        return { variant: "Record", fields: entries };
      }
      case "Union": {
        const parts = unionCases(alternatives(shape), {
          ...source,
          type: shape,
        }, symbols);
        const matches = parts.flatMap((entry, tag) =>
          checker.isTypeAssignableTo(type, entry.type) ? [tag] : []
        );
        if (matches.length !== 1) return wrong();
        const tag = matches[0];
        return {
          variant: "Union",
          tag,
          payload: literal(
            type,
            target.cases.get(tag)!,
            parts[tag].type,
            source,
          ),
        };
      }
      default:
        break;
    }
    return wrong();
  };

  return {
    types,
    constants,
    recordFields,
    addType,
    addConstant,
    lower,
    setRow,
    reserveRow(fieldCount: number): TypeId {
      const row: TypeDef = { variant: "Row", fields: new Map() };
      return fieldCount ? types.push(row) - 1 : addType(row);
    },
    defaultConstant(
      source: SourceType,
      id: TypeId,
      value: ts.Type,
    ): ConstantId {
      return addConstant({
        variant: "Value",
        ty: id,
        value: literal(value, id, source.type, source),
      });
    },
  };
}

/** Allocates a qualified path for a property of a record. */
export function childPath(path: string, name: string): string {
  return `${path}.${name.replaceAll("\\", "\\\\").replaceAll(".", "\\.")}`;
}

/** Gets a single scope or default brand through an optional wrapper. */
export function fieldBrand(
  source: SourceType,
  name: string,
  symbols: Symbols,
): ts.Type | undefined {
  const values = new Set(
    alternatives(source.type).flatMap((part) => {
      const value = brand(part, name, symbols);
      return value ? [value] : [];
    }),
  );
  if (values.size > 1) throw new Error(`Conflicting ${name} declarations.`);
  return values.values().next().value;
}
