/** Restores the names that a plan replaces with numbers. */

import { isPlainObject } from "@commonfabric/js-values/types";

import type { ValueShape } from "./ir.ts";

/**
 * Names the record fields and enum cases of a value by its shape in the plan.
 * A union of records or scalars becomes its current case. An optional field that
 * the value leaves out stays absent. A part of any other kind is returned as the
 * core delivered it.
 */
export function restoreNames(shape: ValueShape, value: unknown): unknown {
  if (value === undefined) return value;
  switch (shape.kind) {
    case "record":
      if (!isPlainObject(value)) throw new TypeError("Expected a record");
      return Object.fromEntries(
        shape.fields.flatMap((f, i) => {
          if (Object.hasOwn(value, i)) {
            return [[f.name, restoreNames(f, value[i])]];
          }
          if (f.kind === "optional") return [];
          throw new TypeError("Expected a required field");
        }),
      );
    case "array":
      if (!Array.isArray(value)) throw new TypeError("Expected an array");
      return value.map((v) => restoreNames(shape.fields[0], v));
    case "optional":
      return restoreNames(shape.fields[0], value);
    case "literal": {
      const current = typeof value === "number" && shape.fields[value];
      if (!current) throw new TypeError("Expected an enum case");
      return current.name;
    }
    case "union": {
      const current = isPlainObject(value) && shape.fields[Number(value.tag)];
      if (!current) throw new TypeError("Expected a union");
      return restoreNames(current, value.payload);
    }
    default:
      return value;
  }
}

/** Names each value before `write` receives it. A mismatched value is refused. */
export function namedWriter(
  shape: ValueShape,
  write: (value: unknown) => boolean,
) {
  return (value: unknown) => {
    let named: unknown;
    try {
      named = restoreNames(shape, value);
    } catch {
      return false;
    }
    return write(named);
  };
}
