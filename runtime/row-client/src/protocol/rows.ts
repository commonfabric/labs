/** Decodes checked view edits without installing a plan or a browser core. */

import { type Bytes, FrameReader } from "./binary.ts";
import type { Described, InterfaceField, StructuralType } from "./describe.ts";
import type { FirstMessage, FrameMessage } from "./messages.ts";
import { readValue, type ResultValue } from "./outcome.ts";

/** Labels are the canonical kernel evidence bytes in value traversal order. */
export interface Column {
  readonly field: InterfaceField;
  readonly wrapped: boolean;
  readonly value?: ResultValue;
  readonly labels: readonly Bytes[];
}

/** Edits apply in order to the window identified by the subscription. */
export type RowEdit =
  | { readonly kind: "existence"; readonly label: Bytes }
  | { readonly kind: "remove"; readonly id: string }
  | { readonly kind: "place"; readonly id: string; readonly at: number }
  | {
    readonly kind: "update";
    readonly id: string;
    readonly label?: Bytes;
    readonly fields: ReadonlyMap<number, Column | undefined>;
  };

/** One row delivery bound to the interface that supplies its field types. */
export interface RowDelivery {
  readonly instance: string;
  readonly planHash: string;
  readonly view: number;
  readonly hasMore: boolean;
  readonly edits: readonly RowEdit[];
}

/** Checks the stored value against the declared shape before exposing it. */
function check(type: StructuralType, value: ResultValue): void {
  switch (type.kind) {
    case "optional":
      return check(type.element, value);
    case "array":
      if (value.kind !== "array") break;
      for (const item of value.items) if (item) check(type.element, item);
      return;
    case "instance":
    case "reference":
      if (value.kind === "ref") return;
      break;
    case "record":
      if (value.kind !== "record") break;
      for (const [id, item] of value.fields) {
        const field = type.fields.find((f) => f.id === id);
        if (!field) throw new TypeError("Unknown record field");
        check(field.type, item);
      }
      return;
    case "union":
      if (value.kind === "union" || value.kind === "enum") {
        const tag = value.kind === "union" ? value.tag : value.value;
        const field = type.fields.find((f) => f.id === tag);
        if (!field) break;
        if (value.kind === "union" && value.value) {
          check(field.type, value.value);
        }
        return;
      }
      break;
    case "scalar": {
      const name = type.name.split("(")[0];
      if (
        name === value.kind ||
        // Stored principals carry the DID as an opaque index key.
        (name === "principal" && value.kind === "opaque") ||
        ((name === "string" || name === "principal") &&
          value.kind === "text") ||
        (["date", "time"].includes(type.name) && value.kind === "int")
      ) return;
    }
  }
  throw new TypeError("Row value disagrees with the declared type");
}

/** Resolves labels only in this packet. Every class starts at its first use. */
function readEdits(
  bytes: Bytes,
  fields: readonly InterfaceField[],
  delta: boolean,
): RowEdit[] {
  if (delta && bytes.length === 0) return [];
  const r = new FrameReader(bytes, "payload");
  if (
    (delta ? (r.u32() !== 1 || r.u8() !== 3) : r.u32() !== 0) || r.u32() !== 1
  ) throw new TypeError("Expected a single row projection");
  r.u32();
  if (r.u32() !== 0) throw new TypeError("Unexpected template slot");
  const classes: Bytes[] = [];
  const label = () => {
    const index = r.u32();
    if (index === classes.length) classes.push(r.blob());
    const bytes = classes[index];
    if (!bytes) throw new TypeError("Invalid label index");
    return bytes;
  };
  const declarations = new Map(fields.map((f) => [f.id, f]));
  const edits = r.list((): RowEdit => {
    const tag = r.u8();
    if (tag === 3) return { kind: "existence", label: label() };
    const id = r.bytes(32).toHex();
    if (tag === 0) return { kind: "remove", id };
    if (tag === 1) return { kind: "place", id, at: r.u32() };
    if (tag !== 2) throw new TypeError("Invalid row edit");
    const existence = r.bool() ? { label: label() } : {};
    const values = new Map<number, Column | undefined>();
    r.list(() => {
      const id = r.u32();
      const field = declarations.get(id);
      if (!field || values.has(id)) {
        throw new TypeError("Invalid column identifier");
      }
      if (!r.bool()) {
        values.set(id, undefined);
        return;
      }
      const wrapped = r.bool();
      const value = r.bool() ? readValue(r) : undefined;
      if (value) check(field.type, value);
      const labels = r.list(label);
      r.list(() => r.bytes(36));
      values.set(id, { field, wrapped, ...(value ? { value } : {}), labels });
    });
    return { kind: "update", id, ...existence, fields: values };
  });
  r.end();
  return edits;
}

/** Refuses a stale description before reading any values. */
export function decodeRows(
  message: FirstMessage | FrameMessage,
  subId: number,
  description: Described,
): RowDelivery {
  const metadata = new FrameReader(message.identifiers, "payload");
  const subs = message.kind === "first"
    ? [message.subId]
    : message.deltas.map((d) => d.subId);
  let selected;
  for (const sub of subs) {
    if (metadata.u32() !== sub) {
      throw new TypeError("Invalid subscription order");
    }
    const item = {
      instance: metadata.bytes(32).toHex(),
      planHash: metadata.bytes(32).toHex(),
      view: metadata.u32(),
      hasMore: metadata.bool(),
    };
    if (subId === sub) selected = item;
  }
  metadata.end();
  if (!selected || selected.planHash !== description.planHash) {
    throw new TypeError("Missing interface for delivery");
  }
  const view = selected.view;
  const declaration = description.exports.find((e) =>
    e.kind !== "verb" && e.id === view
  );
  const bytes = message.kind === "first"
    ? message.rows
    : message.deltas.find((d) => d.subId === subId)?.delta;
  if (
    !bytes || !declaration || declaration.kind === "verb" ||
    declaration.rows.kind !== "record"
  ) throw new TypeError("Unknown row export");
  return {
    ...selected,
    edits: readEdits(bytes, declaration.rows.fields, message.kind === "frame"),
  };
}
