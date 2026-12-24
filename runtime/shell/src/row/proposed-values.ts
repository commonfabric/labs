/**
 * Reads the values that an agent proposes for an action, and checks them
 * against the types that the action declares. A value has the form in which
 * the agent sends it later (`input()` in `runtime/core/client/src/values.rs`).
 */

import {
  type Address,
  parseAddressLenient,
} from "@commonfabric/client/address";
import {
  admitsNull,
  besideNull,
  type InterfaceField,
  isNull,
  type StructuralType,
} from "@commonfabric/client/protocol";
import { isPrincipalDID } from "@commonfabric/identity/principal";

/** The parts of `JSON` that TypeScript's library does not declare. */
const json = JSON as unknown as {
  parse(
    text: string,
    read: (key: string, value: unknown, token: { source: string }) => unknown,
  ): unknown;
  rawJSON?(text: string): unknown;
  isRawJSON(value: unknown): value is { rawJSON: string };
};

/** Tells whether this browser gives the text of a number that it parses. */
export function readsNumbers() {
  let text: string | undefined;
  json.parse("0", (_, __, token?) => text = token?.source);
  return text === "0" && json.rawJSON !== undefined;
}

type Members = Readonly<Record<string, unknown>>;

function isRecord(value: unknown): value is Members {
  return typeof value === "object" && value !== null &&
    !Array.isArray(value) && !json.isRawJSON(value);
}

/** Tells whether a value is a whole number in a range, or of 64 bits. */
function isInteger(value: unknown, min = -(2n ** 63n), max = 2n ** 63n - 1n) {
  if (!json.isRawJSON(value)) return false;
  const text = value.rawJSON;
  if (!/^(0|-?[1-9]\d{0,18})$/.test(text)) return false;
  const number = BigInt(text);
  return number >= min && number <= max;
}

const specialNumbers: unknown[] = ["-0", "NaN", "+Infinity", "-Infinity"];

/** Tells whether a value is a number, or names one that JSON cannot write. */
function isNumber(value: unknown) {
  if (json.isRawJSON(value)) return Number.isFinite(Number(value.rawJSON));
  return isRecord(value) && Object.keys(value).length === 1 &&
    specialNumbers.includes(value["/SpecialNumber@1"]);
}

/** Tells whether a value is a text, or the units of one that is not Unicode. */
function isText(value: unknown) {
  if (typeof value === "string") return true;
  if (!isRecord(value) || Object.keys(value).length !== 1) return false;
  const { utf16 } = value;
  return Array.isArray(utf16) &&
    utf16.every((unit) => isInteger(unit, 0n, 0xffffn)) &&
    !utf16.map(({ rawJSON }) => String.fromCharCode(Number(rawJSON))).join("")
      .isWellFormed();
}

function isHex(value: unknown, bytes?: number) {
  return typeof value === "string" && /^([0-9a-f]{2})*$/i.test(value) &&
    (bytes === undefined || value.length === 2 * bytes);
}

function takesScalar(name: string, value: unknown) {
  switch (name) {
    case "bool":
    case "boolean":
      return typeof value === "boolean";
    case "number":
      return isNumber(value);
    case "int":
    case "time":
    case "date":
      return isInteger(value);
    case "text":
    case "string":
      return isText(value);
    case "bytes":
    case "opaque":
      return isHex(value);
    case "blob":
      return isRecord(value) && isHex(value.hash, 32) &&
        isHex(value.receipt) && typeof value.mediaType === "string" &&
        isInteger(value.size, 0n);
    case "principal":
      return isPrincipalDID(value);
    case "null":
    case "unit":
    case "undefined":
      return value === null;
  }
  // No other type has values that JSON can write.
  return isRecord(value) && json.isRawJSON(value.scale) &&
    name === "decimal(" + value.scale.rawJSON + ")" &&
    isInteger(value.coefficient);
}

/** Reads an address in the target's deployment that names no part of a row. */
function near(value: unknown, target: Address) {
  if (typeof value !== "string") return;
  try {
    const address = parseAddressLenient(value);
    const { authority: { host, port }, tokens } = address;
    if (
      host === target.authority.host && port === target.authority.port &&
      !tokens.length
    ) return address;
  } catch {
    // It is not an address.
  }
}

/** Tells whether an action on `target` takes a value for this type. */
function takes(type: StructuralType, value: unknown, target: Address): boolean {
  switch (type.kind) {
    case "scalar":
      return takesScalar(type.name, value);
    case "optional":
      return value === null && !admitsNull(type.element) ||
        takes(type.element, value, target);
    case "array":
      return Array.isArray(value) &&
        value.every((item) => takes(type.element, item, target));
    case "record":
      return takesFields(type.fields, value, target);
    case "union": {
      const unnamed = value === null
        ? type.fields.find((field) => isNull(field.type))
        : besideNull(type);
      if (unnamed) return takes(unnamed.type, value, target);
      if (typeof value === "string") {
        // A text names a case that has no value.
        return type.fields.some((field) =>
          field.name === value && field.type.kind === "scalar" &&
          field.type.name === "unit"
        );
      }
      if (!isRecord(value) || Object.keys(value).length !== 1) return false;
      return type.fields.some((field) =>
        Object.hasOwn(value, field.name) &&
        takes(field.type, value[field.name], target)
      );
    }
    case "reference": {
      const row = near(isRecord(value) ? value.address : value, target);
      return row?.entity?.kind === "row" && row.space === target.space &&
        (!isRecord(value) || isInteger(value.relation, 0n, 0xffff_ffffn));
    }
    case "instance": {
      if (typeof value === "string" && !value.includes("://")) {
        return /^(cfrow1:)?[0-9a-f]{64}$/i.test(value);
      }
      const address = near(value, target);
      return !!address && address.space !== null &&
        ["root", "row"].includes(address.entity?.kind ?? "root");
    }
  }
}

function takesFields(
  fields: readonly InterfaceField[],
  value: unknown,
  target: Address,
): value is Members {
  return isRecord(value) &&
    Object.keys(value).every((name) => fields.some((f) => f.name === name)) &&
    fields.every(({ name, optional, type }) =>
      Object.hasOwn(value, name) ? takes(type, value[name], target) : optional
    );
}

/**
 * Reads the values from their text, or returns nothing where the action does
 * not take them. Each number keeps its text, because a parsed one can differ.
 */
export function proposedValues(
  fields: readonly InterfaceField[],
  text: string,
  target: Address,
) {
  let values: unknown;
  try {
    values = json.parse(
      text,
      (_, value, { source }) =>
        typeof value === "number" ? json.rawJSON!(source) : value,
    );
  } catch {
    return;
  }
  if (takesFields(fields, values, target)) {
    return new Map(Object.entries(values));
  }
}
