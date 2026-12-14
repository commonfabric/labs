/** Converts model data to CRAB inputs using only the declared argument types. */

import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  FrameWriter,
  type InterfaceField,
  type StructuralType,
} from "@commonfabric/row-client/protocol";

import type { RowTool } from "./tools.ts";

/** Keeps session knowledge separate from the names a single turn can use. */
export class TurnHandleTable {
  readonly #known = new Set<string>();
  readonly #byId = new Map<string, string>();
  readonly #byHandle = new Map<string, string>();
  readonly #space?: string;
  readonly #authority?: string;

  /** Constructs an instance for a single authenticated space. */
  constructor(space?: string, authority?: string) {
    this.#space = space;
    this.#authority = authority;
  }

  /** Registers a row only after the whole observation passes disclosure checks. */
  mint(id: string): string {
    if (!/^[0-9a-f]{64}$/.test(id)) throw new TypeError("Invalid row ID");
    const existing = this.#byId.get(id);
    if (existing) return existing;
    const handle = "h" + crypto.getRandomValues(new Uint8Array(12)).toHex();
    this.#byId.set(id, handle);
    this.#byHandle.set(handle, id);
    this.#known.add(id);
    return handle;
  }

  /** Drops turn names while retaining identifiers released to the session. */
  clear() {
    this.#byHandle.clear();
    this.#byId.clear();
  }

  /** Resolves a current handle or a canonical address of a known row. */
  resolve(input: string): string {
    const id = this.#byHandle.get(input);
    if (id) return id;
    if (input.startsWith("cf://")) {
      const { space, entity, tokens, authority } = parseAddressStrict(input);
      const host = authority.host +
        (authority.port ? ":" + authority.port : "");
      if (
        entity?.kind === "row" && tokens.length === 0 &&
        (!this.#space || space === this.#space) &&
        (!this.#authority || host === this.#authority) &&
        this.#known.has(entity.id.toHex())
      ) return entity.id.toHex();
    }
    throw new TypeError("Unknown row reference");
  }
}

/** Refuses missing, ambiguous and additional fields before writing a record. */
function entries(fields: readonly InterfaceField[], value: unknown) {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError("Expected record arguments");
  }
  const supplied = new Map(Object.entries(value));
  const result: [InterfaceField, unknown][] = [];
  for (const field of fields) {
    if (!supplied.has(field.name)) {
      if (field.optional) continue;
      throw new TypeError("Missing tool argument");
    }
    result.push([field, supplied.get(field.name)]);
    supplied.delete(field.name);
  }
  if (supplied.size) throw new TypeError("Unknown tool argument");
  return result;
}

/** Preserves signed 64-bit arguments even when supplied as decimal strings. */
function integer(value: unknown) {
  if (
    typeof value !== "bigint" && !Number.isSafeInteger(value) &&
    !(typeof value === "string" && /^-?\d{1,19}$/.test(value))
  ) {
    throw new TypeError("Expected integer");
  }
  const n = BigInt(String(value));
  if (BigInt.asIntN(64, n) !== n) throw new RangeError("Integer out of range");
  return BigInt.asUintN(64, n);
}

/** Only the argument encoder can report a correctable error before dispatch. */
export class RowArgumentError extends TypeError {}

/**
 * Encodes the ABI's event field table or ordered query literals. The reserved
 * row query takes a binary identifier. Event references use the handle tag.
 */
export function encodeToolArguments(
  schema: Pick<RowTool, "input" | "kind">,
  rawArgs: unknown,
  handles: TurnHandleTable,
) {
  try {
    return encodeArguments(schema, rawArgs, handles);
  } catch (cause) {
    if (cause instanceof TypeError || cause instanceof RangeError) {
      throw new RowArgumentError(cause.message, { cause });
    }
    throw cause;
  }
}

function encodeArguments(
  schema: Pick<RowTool, "input" | "kind">,
  rawArgs: unknown,
  handles: TurnHandleTable,
) {
  const w = new FrameWriter("payload");
  const query = schema.kind !== "verb";

  /** Writes fields in permanent ID order for byte-stable event replay. */
  function record(fields: readonly InterfaceField[], data: unknown) {
    const pairs = entries(fields, data).sort(([a], [b]) => a.id - b.id);
    w.list(pairs, ([field, value]) => {
      w.u32(field.id);
      write(field.type, value);
    });
  }

  /** Selects a wire tag from the declaration before inspecting model data. */
  function write(type: StructuralType, value: unknown): void {
    switch (type.kind) {
      case "reference": {
        if (typeof value !== "string") break;
        const id = Uint8Array.fromHex(handles.resolve(value));
        w.u8(query ? 5 : 22);
        return query ? w.blob(id) : w.bytes(id);
      }
      case "record":
        w.u8(9);
        return record(type.fields, value);
      case "array":
        if (!Array.isArray(value)) break;
        w.u8(8);
        return w.list(value, (item) => write(type.element, item));
      case "optional":
        if (value === null) return w.u8(0);
        if (!query) w.u8(26);
        return write(type.element, value);
      case "union": {
        const tag = typeof value === "string"
          ? value
          : value && typeof value === "object" &&
              Object.keys(value).length === 1
          ? Object.keys(value)[0]
          : undefined;
        const field = type.fields.find((f) => f.name === tag);
        if (!field) break;
        if (typeof value === "string") {
          if (field.type.kind !== "scalar" || field.type.name !== "unit") break;
          w.u8(7);
          return w.u32(field.id);
        }
        w.u8(12);
        w.u32(field.id);
        return write(field.type, entries([field], value)[0][1]);
      }
      case "scalar": {
        const name = type.name;
        // The reserved instantiate verb declares a scalar record. Its keys
        // are input IDs and each value carries its own literal type.
        if (
          name === "record" && value && typeof value === "object" &&
          !Array.isArray(value)
        ) {
          w.u8(9);
          return w.list(
            Object.entries(value).sort(([a], [b]) => Number(a) - Number(b)),
            ([key, literal]) => {
              if (
                !/^(0|[1-9]\d*)$/.test(key) || Number(key) > 0xffffffff ||
                !literal || typeof literal !== "object" ||
                !("kind" in literal) || typeof literal.kind !== "string"
              ) throw new TypeError("Invalid binding");
              w.u32(Number(key));
              const item = "value" in literal ? literal.value : null;
              if (
                literal.kind === "enum" && typeof item === "number" &&
                Number.isInteger(item) && item >= 0 && item <= 0xffffffff
              ) {
                w.u8(7);
                return w.u32(item);
              }
              if (
                !["int", "bool", "text", "bytes", "number", "unit"].includes(
                  literal.kind,
                )
              ) throw new TypeError("Invalid binding type");
              write({ kind: "scalar", name: literal.kind }, item);
            },
          );
        }
        if (
          ["string", "text", "principal"].includes(name) &&
          typeof value === "string"
        ) {
          w.u8(name === "principal" ? 23 : 4);
          return w.text(value);
        }
        if (name === "bool" && typeof value === "boolean") {
          w.u8(1);
          return w.bool(value);
        }
        if (
          name === "number" && typeof value === "number" &&
          Number.isFinite(value)
        ) {
          w.u8(3);
          return w.f64(value);
        }
        if (["int", "date", "time"].includes(name)) {
          w.u8(name === "int" ? 2 : name === "time" ? 14 : 15);
          return w.u64(integer(value));
        }
        const decimal = /^decimal\((\d+)\)$/.exec(name);
        if (decimal) {
          w.u8(13);
          w.u64(integer(value));
          return w.u32(Number(decimal[1]));
        }
        if (
          (name === "bytes" || name === "opaque") && Array.isArray(value) &&
          value.every((n) => Number.isInteger(n) && n >= 0 && n <= 255)
        ) {
          w.u8(name === "bytes" ? 5 : 24);
          return w.blob(Uint8Array.from(value));
        }
        if (name === "null" && value === null) return w.u8(6);
        if (name === "unit" && value === null) return w.u8(0);
      }
    }
    throw new TypeError("Invalid tool argument for declared type");
  }

  if (schema.input.kind !== "record") {
    throw new TypeError("Expected tool record");
  }
  if (query) {
    const args = entries(schema.input.fields, rawArgs);
    if (args.length !== schema.input.fields.length) {
      throw new TypeError("Missing query parameter");
    }
    w.list(args, ([field, value]) => write(field.type, value));
  } else record(schema.input.fields, rawArgs);
  return w.finish();
}
