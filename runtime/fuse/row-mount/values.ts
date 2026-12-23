/** Converts exported CRAB values and event records at the JSON file boundary. */

import { isPlainObject } from "@commonfabric/js-values/types";
import { parseAddressStrict } from "@commonfabric/client/address";
import {
  admitsNull,
  besideNull,
  FrameWriter,
  type InterfaceField,
  isNull,
  type ResultValue,
  type StructuralType,
} from "@commonfabric/client/protocol";

/** Renders integers without rounding and binary evidence as lowercase hex. */
export function json(value: unknown) {
  return JSON.stringify(
    value,
    (_, item) =>
      typeof item === "bigint"
        ? Number.isSafeInteger(Number(item)) ? Number(item) : String(item)
        : item instanceof Uint8Array
        ? item.toHex()
        : item instanceof Map
        ? Object.fromEntries(item)
        : item,
  );
}

/** Resolves nested identifiers using only the delivered interface. */
export function visible(
  value: ResultValue,
  type: StructuralType,
  reference: (id: string) => string,
): unknown {
  if (type.kind === "optional") return visible(value, type.element, reference);
  switch (value.kind) {
    case "unit":
      return null;
    case "ref":
      return reference(value.value);
    case "array": {
      if (type.kind !== "array") break;
      return value.items.map((item) =>
        item ? visible(item, type.element, reference) : null
      );
    }
    case "record": {
      if (type.kind !== "record") break;
      return Object.fromEntries(type.fields.flatMap((f) => {
        const item = value.fields.get(f.id);
        return item ? [[f.name, visible(item, f.type, reference)]] : [];
      }));
    }
    case "enum":
    case "union": {
      if (type.kind !== "union") break;
      const tag = value.kind === "enum" ? value.value : value.tag;
      const field = type.fields.find((f) => f.id === tag);
      if (!field) break;
      if (isNull(field.type)) return null;
      if (value.kind === "union" && value.value && besideNull(type)) {
        return visible(value.value, field.type, reference);
      }
      return value.kind === "union" && value.value
        ? { [field.name]: visible(value.value, field.type, reference) }
        : field.name;
    }
    case "vector":
      return value.bits;
    case "blob":
      return { type: value.mediaType, size: value.size };
    case "decimal":
      return { coefficient: value.coefficient, scale: value.scale };
    default:
      return value.value;
  }
  throw new TypeError("Missing value declaration");
}

function integer(value: unknown) {
  if (
    !(typeof value === "number" && Number.isSafeInteger(value)) &&
    !(typeof value === "string" && /^-?\d{1,19}$/.test(value))
  ) throw new TypeError("Expected an integer");
  const n = BigInt(value);
  if (BigInt.asIntN(64, n) !== n) throw new RangeError("Integer out of range");
  return BigInt.asUintN(64, n);
}

/** Writes the event argument ABI. Its outer record has no value tag. */
export function argumentsFor(type: StructuralType, input: unknown) {
  const w = new FrameWriter("payload");
  function record(fields: readonly InterfaceField[], data: unknown) {
    if (!isPlainObject(data)) {
      throw new TypeError("Expected an argument object");
    }
    const present = fields.filter((f) => Object.hasOwn(data, f.name));
    if (
      present.length !== Object.keys(data).length ||
      fields.some((f) => !f.optional && !Object.hasOwn(data, f.name))
    ) throw new TypeError("Invalid event fields");
    w.list(present.sort((a, b) => a.id - b.id), (f) => {
      w.u32(f.id);
      write(f.type, data[f.name]);
    });
  }
  function write(t: StructuralType, v: unknown) {
    switch (t.kind) {
      case "record":
        w.u8(9);
        return record(t.fields, v);
      case "array":
        if (Array.isArray(v)) {
          w.u8(8);
          return w.list(v, (item) => write(t.element, item));
        }
        break;
      case "optional":
        if (v === null && !admitsNull(t.element)) return w.u8(0);
        w.u8(26);
        return write(t.element, v);
      case "union": {
        const unnamed = v === null
          ? t.fields.find((f) => isNull(f.type))
          : besideNull(t);
        if (unnamed) {
          w.u8(12);
          w.u32(unnamed.id);
          return write(unnamed.type, v);
        }
        const name = typeof v === "string"
          ? v
          : isPlainObject(v) && Object.keys(v).length === 1
          ? Object.keys(v)[0]
          : undefined;
        const field = t.fields.find((f) => f.name === name);
        if (!field) break;
        if (
          typeof v === "string" && field.type.kind === "scalar" &&
          field.type.name === "unit"
        ) {
          w.u8(7);
          return w.u32(field.id);
        }
        if (isPlainObject(v)) {
          w.u8(12);
          w.u32(field.id);
          return write(field.type, v[field.name]);
        }
        break;
      }
      case "reference":
        if (typeof v === "string") {
          parseAddressStrict(v);
          w.u8(4);
          return w.text(v);
        }
        break;
      case "scalar": {
        switch (t.name.split("(")[0]) {
          case "unit":
            if (v === null) return w.u8(0);
            break;
          case "null":
            if (v === null) return w.u8(6);
            break;
          case "bool":
            if (typeof v === "boolean") {
              w.u8(1);
              return w.bool(v);
            }
            break;
          case "time":
          case "date":
          case "int":
            w.u8(t.name === "time" ? 14 : t.name === "date" ? 15 : 2);
            return w.u64(integer(v));
          case "number":
            if (typeof v === "number" && Number.isFinite(v)) {
              w.u8(3);
              return w.f64(v);
            }
            break;
          case "string":
          case "text":
          case "principal":
            if (typeof v === "string") {
              w.u8(t.name === "principal" ? 23 : 4);
              return w.text(v);
            }
            break;
          case "bytes":
          case "opaque":
            if (typeof v === "string") {
              w.u8(t.name === "bytes" ? 5 : 24);
              return w.blob(Uint8Array.fromHex(v));
            }
            break;
          case "decimal":
            if (
              isPlainObject(v) && typeof v.scale === "number" &&
              t.name === "decimal(" + v.scale + ")"
            ) {
              w.u8(13);
              w.u64(integer(v.coefficient));
              return w.u32(v.scale);
            }
        }
      }
    }
    throw new TypeError("Invalid event value");
  }
  if (type.kind !== "record") throw new TypeError("Expected an event record");
  record(type.fields, input);
  return w.finish();
}
