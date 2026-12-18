/** Maps typed values in both directions through one frame's identity tables. */

import { isPlainObject } from "@commonfabric/js-values/types";
import type {
  GuestBlob,
  GuestPrincipalHandle,
  GuestRowHandle,
} from "@commonfabric/pattern-language/guest";

import type { BlobRef } from "../protocol/blob.ts";

/** Decoded field names and their plan types. */
export type GuestFields = Readonly<Record<string, GuestType>>;

/** Value positions where the binding determines the meaning of a string. */
export type GuestType =
  | "string"
  | "number"
  | "bigint"
  | "boolean"
  | "undefined"
  | "decimal"
  | "bytes"
  | "principal"
  | "ref"
  | "blob"
  | { optional: GuestType }
  | { array: GuestType }
  | { record: GuestFields }
  | { literal: readonly string[] };

/** Allocates stable random names in one namespace for one frame. */
function handles<H extends string>() {
  const names = new Map<string, H>();
  const originals = new Map<string, string>();
  return {
    give(id: string): H {
      let handle = names.get(id);
      if (!handle) {
        handle = crypto.randomUUID() as string as H;
        names.set(id, handle);
        originals.set(handle, id);
      }
      return handle;
    },
    resolve(handle: string) {
      const id = originals.get(handle);
      if (id === undefined) throw new TypeError("Unknown guest handle");
      return id;
    },
    clear() {
      names.clear();
      originals.clear();
    },
  };
}

/** Keeps row, principal and file names disjoint even for identical source IDs. */
export function createGuestHandles() {
  const rows = handles<GuestRowHandle>();
  const principals = handles<GuestPrincipalHandle>();
  const blobs = handles<string>();
  const files = new Map<string, BlobRef>();

  /** Converts only declared fields and rejects surplus arguments from the port. */
  function convert(
    type: GuestType,
    value: unknown,
    incoming: boolean,
  ): unknown {
    if (typeof type === "object") {
      if ("optional" in type) {
        return value === undefined
          ? undefined
          : convert(type.optional, value, incoming);
      }
      if (
        "array" in type && Array.isArray(value) &&
        Object.keys(value).length === value.length
      ) {
        return Array.from(value, (item) => convert(type.array, item, incoming));
      }
      if ("record" in type && isPlainObject(value)) {
        const fields = type.record;
        if (
          incoming &&
          Object.keys(value).some((key) => !Object.hasOwn(fields, key))
        ) {
          throw new TypeError("Unexpected guest argument");
        }
        return Object.fromEntries(
          Object.entries(fields).map(([key, field]) => [
            key,
            convert(
              field,
              Object.hasOwn(value, key) ? value[key] : undefined,
              incoming,
            ),
          ]),
        );
      }
      if (
        "literal" in type && typeof value === "string" &&
        type.literal.includes(value)
      ) return value;
    } else if (type === "principal" || type === "ref") {
      if (typeof value === "string") {
        const table = type === "principal" ? principals : rows;
        return incoming ? table.resolve(value) : table.give(value);
      }
    } else if (type === "blob" && isPlainObject(value)) {
      if (incoming) {
        const file = typeof value.blob === "string" && files.get(value.blob);
        if (
          file && value.type === file.mediaType &&
          value.size === Number(file.size)
        ) return file;
      } else if (
        value.kind === "blob" && typeof value.space === "string" &&
        typeof value.hash === "string" &&
        typeof value.size === "bigint" && typeof value.mediaType === "string"
      ) {
        const blob = blobs.give(
          [value.space, value.hash, value.size, value.mediaType].join(":"),
        );
        files.set(blob, {
          kind: "blob",
          space: value.space,
          hash: value.hash,
          size: value.size,
          mediaType: value.mediaType,
        });
        return {
          blob,
          type: value.mediaType,
          size: Number(value.size),
        } satisfies GuestBlob;
      }
    } else if (
      type === "bytes" && value instanceof Uint8Array &&
      value.buffer instanceof ArrayBuffer
    ) {
      // Only the visible range may cross the port.
      return value.slice();
    } else if (
      type === "decimal" && typeof value === "string" &&
      /^-?\d+(?:\.\d+)?$/.test(value)
    ) {
      return value;
    } else if (type === "number" && Number.isFinite(value)) {
      return value;
    } else if (
      (type === "string" || type === "boolean" || type === "bigint" ||
        type === "undefined") && typeof value === type
    ) {
      return value;
    }
    throw new TypeError("Guest value does not match its binding");
  }

  return {
    row: rows.give,
    principal: principals.give,
    project: (type: GuestType, value: unknown) => convert(type, value, false),
    argument: (type: GuestType, value: unknown) => convert(type, value, true),
    clear() {
      rows.clear();
      principals.clear();
      blobs.clear();
      files.clear();
    },
  };
}
