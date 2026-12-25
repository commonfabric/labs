/** Decodes checked view edits without installing a plan or a browser core. */

import { utf8Compare } from "@commonfabric/text/utf8";
import { type Bytes, FrameReader } from "./binary.ts";
import type { Described, InterfaceField, StructuralType } from "./describe.ts";
import type { FirstMessage, FrameMessage } from "./messages.ts";
import { readValue, type ResultValue } from "./outcome.ts";

const unavailableReasons = [
  "pending",
  "syncing",
  "refused",
  "error",
  "obsolete",
] as const;

/** Labels are the canonical kernel evidence bytes in value traversal order. */
export interface Column {
  readonly field: InterfaceField;
  readonly wrapped: boolean;
  readonly value?: ResultValue;
  /** Why the column has no value. Its one label is the label of the reason. */
  readonly unavailable?: typeof unavailableReasons[number];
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
    readonly fields: RowColumns;
  };

/** The columns of one row by field identifier. */
export type RowColumns = ReadonlyMap<number, Column | undefined>;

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
        (name === "null" && value.kind === "unit") ||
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

type ProjectedColumn = Omit<Column, "field">;
type ProjectionEdit =
  | Exclude<RowEdit, { kind: "update" }>
  | {
    kind: "update";
    id: string;
    support?: number;
    label?: Bytes;
    fields: Map<number, ProjectedColumn | undefined>;
  };

// Browser deliveries can include storage rows for prediction. Only the
// checked windows supply the labels and provenance of a reviewed control.
function skipPredictionRow(r: FrameReader) {
  r.u32(); // relation
  r.bytes(32);
  r.u64(); // version
  r.u32(); // existence label
  if (r.bool()) r.u64(); // occurrence
  if (r.bool()) r.u64(); // expiry
  r.list(() => {
    r.u32(); // field
    r.u32(); // label
    if (r.bool()) readValue(r);
  });
}

/** Marks what an event left in this tab, among the entries of a delta. */
const TAB_VALUE = 4;

/**
 * Returns true if a delta brings values of this tab and no rows. The server
 * sends one while another space that the page reads is in use, and the rows
 * follow later (CLIENT-16).
 */
export function hasOnlyTabValues(delta: Bytes): boolean {
  if (!delta.length) return false;
  const r = new FrameReader(delta, "payload");
  const entries = r.u32();
  for (let n = 0; n < entries; n++) {
    if (r.u8() !== TAB_VALUE) return false;
    r.blob();
  }
  return entries > 0;
}

/** Resolves the packet-local label table shared by all delivered windows. */
export function projectionEdits(
  bytes: Bytes,
  delta: boolean,
  mode: "row" | "review" = "row",
) {
  const r = new FrameReader(bytes, "payload");
  if (!delta) {
    r.list(() => skipPredictionRow(r), mode === "review" ? undefined : 0);
    const rest = r.rest();
    if (!rest.length && mode === "review") return [];
    const views = new FrameReader(rest, "payload");
    const windows = readWindows(views);
    views.end();
    return windows;
  }
  let windows: ReturnType<typeof readWindows> | undefined;
  let left = false;
  r.list(() => {
    const tag = r.u8();
    if (tag === 3 && !windows) windows = readWindows(r);
    // Only the browser core reads what an event left in this tab.
    else if (tag === TAB_VALUE) {
      r.blob();
      left = true;
    } else if (mode === "review" && (tag === 0 || tag === 2)) {
      skipPredictionRow(r);
    } else if (mode === "review" && tag === 1) r.bytes(36);
    else throw new TypeError("Expected a confirmed projection");
  });
  if (!windows && !left && mode !== "review") {
    throw new TypeError("Expected a confirmed projection");
  }
  // A window change appends the optional row cursor and requested count.
  const trailer = r.rest();
  if (trailer.length) {
    const window = new FrameReader(trailer, "payload");
    if (window.bool()) window.bytes(32);
    window.u32();
    window.end();
  }
  return windows ?? [];
}

function readWindows(r: FrameReader) {
  const classes: Bytes[] = [];
  const label = () => {
    const index = r.u32();
    if (index === classes.length) classes.push(r.blob());
    const bytes = classes[index];
    if (!bytes) throw new TypeError("Invalid label index");
    return bytes;
  };
  return r.list(() => {
    const view = r.u32();
    const template = r.u32();
    const edits = r.list((): ProjectionEdit => {
      const tag = r.u8();
      if (tag === 3) return { kind: "existence", label: label() };
      const id = r.bytes(32).toHex();
      if (tag === 0) return { kind: "remove", id };
      if (tag === 1) return { kind: "place", id, at: r.u32() };
      if (tag !== 2 && tag !== 4) throw new TypeError("Invalid row edit");
      const support = tag === 4 ? r.u32() : undefined;
      const existence = r.bool() ? { label: label() } : {};
      const fields = new Map<number, ProjectedColumn | undefined>();
      r.list(() => {
        const id = r.u32();
        if (fields.has(id)) throw new TypeError("Duplicate column");
        if (!r.bool()) return fields.set(id, undefined);
        const state = r.u8();
        if (state > 2) throw new TypeError("Invalid column state");
        const unavailable = state === 2
          ? unavailableReasons[r.u8()]
          : undefined;
        if (state === 2 && !unavailable) throw new TypeError("Invalid reason");
        const value = state !== 2 && r.bool() ? readValue(r) : undefined;
        const labels = r.list(label);
        if (unavailable && labels.length !== 1) {
          throw new TypeError("Expected the label of a reason");
        }
        r.list(() => r.bytes(36));
        return fields.set(id, {
          wrapped: state === 1,
          ...(value ? { value } : {}),
          ...(unavailable ? { unavailable } : {}),
          labels,
        });
      });
      return { kind: "update", id, support, ...existence, fields };
    });
    return { view, template, edits };
  });
}

function readEdits(
  bytes: Bytes,
  fields: readonly InterfaceField[],
  delta: boolean,
): RowEdit[] {
  if (delta && !bytes.length) return [];
  const windows = projectionEdits(bytes, delta);
  if (delta && !windows.length) return [];
  if (windows.length !== 1 || windows[0].template !== 0) {
    throw new TypeError("Expected a single row projection");
  }
  const declarations = new Map(fields.map((f) => [f.id, f]));
  return windows[0].edits.map((edit): RowEdit => {
    if (edit.kind !== "update") return edit;
    if (edit.support !== undefined) {
      throw new TypeError("Unexpected support row");
    }
    const values = new Map<number, Column | undefined>();
    for (const [id, column] of edit.fields) {
      const field = declarations.get(id);
      if (!field) throw new TypeError("Invalid column identifier");
      if (column?.value) check(field.type, column.value);
      values.set(id, column && { field, ...column });
    }
    return {
      kind: "update",
      id: edit.id,
      ...(edit.label && { label: edit.label }),
      fields: values,
    };
  });
}

const rowBindingBytes = 4 + 32 + 32 + 4 + 1;
const mixedFrame = 0xffff_ffff;

/** Refuses a stale description before reading any values. */
export function decodeRows(
  message: FirstMessage | FrameMessage,
  subId: number,
  description: Described,
): RowDelivery {
  let bindings = message.identifiers;
  const subs = message.kind === "first"
    ? [message.subId]
    : message.deltas.map((d) => d.subId);
  let start = 0;
  // Flat frames can use the marker as a subscription ID. In mixed frames
  // the counted bindings precede browser policies, but row deltas come last.
  const flatWithMarker = subs[0] === mixedFrame &&
    bindings.length === subs.length * rowBindingBytes;
  if (message.kind === "frame" && !flatWithMarker && bindings.length) {
    const prefix = new FrameReader(bindings, "payload");
    if (prefix.u32() === mixedFrame) {
      const count = prefix.u32();
      if (count === 0 || count > subs.length) {
        throw new TypeError("Invalid row binding count");
      }
      bindings = prefix.bytes(count * rowBindingBytes);
      start = subs.length - count;
    }
  }
  const metadata = new FrameReader(bindings, "payload");
  let selected: Omit<RowDelivery, "edits"> | undefined;
  for (let i = start; i < subs.length; i++) {
    const sub = subs[i];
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
  const owns = (e: Described["exports"][number]) =>
    e.origin
      ? e.origin.instance === selected?.instance &&
        e.origin.planHash === selected.planHash
      : selected?.planHash === description.planHash;
  if (
    !selected ||
    selected.planHash !== description.planHash &&
      !description.exports.some(owns)
  ) {
    throw new TypeError("Missing interface for delivery");
  }
  const view = selected.view;
  const declaration = description.exports.find((e) =>
    e.kind !== "verb" && e.id === view && owns(e)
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

/**
 * Returns the items of an exported list from a baseline with all its rows.
 *
 * A pattern delivers a list as one row whose only column holds an array, or as
 * a row per item. Such a row holds the item in its only column, or each field of
 * the item in a column of its own. An only column that holds the array or the
 * item has the name of the list. An array numbers the fields of a record in the
 * order of their names, so an item assembled from columns has them numbered that
 * way. One column without a value makes the whole list unavailable.
 *
 * The rows of two kinds of lists cannot be told from another form, so they are
 * not supported: lists of arrays, and lists of items with a single field that
 * has the name of the list.
 */
export function listItems(
  name: string,
  type: StructuralType,
  edits: readonly RowEdit[],
): readonly (ResultValue | undefined)[] {
  if (type.kind !== "record") throw new TypeError("Expected an exported list");
  const columns = new Map(
    edits.filter((e) => e.kind === "update").map((e) => [e.id, e.fields]),
  );
  const rows = edits.filter((e) => e.kind === "place")
    .sort((a, b) => a.at - b.at)
    .map(({ id }) => {
      const row = columns.get(id);
      if (!row) throw new TypeError("Row without columns");
      for (const column of row.values()) {
        if (column?.unavailable) {
          throw new Error(`List unavailable: ${column.unavailable}`);
        }
      }
      return row;
    });
  const [column] = type.fields;
  if (type.fields.length === 1 && column.name === name) {
    const values = rows.map((row) => row.get(column.id)?.value);
    const { kind } = column.type.kind === "optional"
      ? column.type.element
      : column.type;
    if (kind !== "array") return values;
    if (values.length !== 1 || values[0]?.kind !== "array") {
      throw new TypeError("Expected one row with an array");
    }
    return values[0].items;
  }
  const fields = type.fields.toSorted((a, b) => utf8Compare(a.name, b.name));
  return rows.map((row) => ({
    kind: "record",
    fields: new Map(
      fields.flatMap(({ id }, index) => {
        const value = row.get(id)?.value;
        return value ? [[index, value] as const] : [];
      }),
    ),
  }));
}
