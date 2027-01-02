/** Decodes checked view edits without installing a plan or a browser core. */

import { utf8Compare } from "@commonfabric/text/utf8";

import {
  type Bytes,
  compareBytes,
  FrameReader,
  MAX_TEXT_UNITS,
} from "./binary.ts";
import type { PatternStep } from "./collaborative.ts";
import type { Described, InterfaceField, StructuralType } from "./describe.ts";
import type { FirstMessage, FrameMessage } from "./messages.ts";
import { readValue, type ResultValue } from "./outcome.ts";

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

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

type ProjectedColumn = Omit<Column, "field"> & {
  /** Row identities named in the field's reference table. */
  readonly references?: readonly Bytes[];
};
type ProjectionEdit =
  | Exclude<RowEdit, { kind: "update" }>
  | {
    /** Why a list of a page has no rows, or that it has rows again. */
    kind: "reason";
    reason?: typeof unavailableReasons[number];
  }
  | {
    kind: "update";
    id: string;
    support?: number;
    label?: Bytes;
    fields: Map<number, ProjectedColumn | undefined>;
  };

/**
 * Consumes one storage row supplied for prediction. Only checked windows
 * supply the labels and provenance of a reviewed control.
 */
export function skipPredictionRow(r: FrameReader) {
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
const tabValue = (tag: number) => tag === 4 || tag === 5;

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
    if (!tabValue(r.u8())) return false;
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
    else if (tabValue(tag)) {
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

/** Reads the windows of a page or one applied pattern. */
export function readWindows(r: FrameReader) {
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
    let placed: string | undefined;
    const edits = r.list((): ProjectionEdit => {
      const previous = placed;
      placed = undefined;
      const tag = r.u8();
      if (tag === 3) return { kind: "existence", label: label() };
      if (tag === 5) {
        if (!r.bool()) return { kind: "reason" };
        const reason = unavailableReasons[r.u8()];
        if (!reason) throw new TypeError("Invalid reason");
        return { kind: "reason", reason };
      }
      const id = tag === 6 ? previous : r.bytes(32).toHex();
      if (!id) throw new TypeError("Expected a preceding placement");
      if (tag === 0) return { kind: "remove", id };
      if (tag === 1) {
        placed = id;
        return { kind: "place", id, at: r.u32() };
      }
      if (tag !== 2 && tag !== 4 && tag !== 6) {
        throw new TypeError("Invalid row edit");
      }
      const support = tag === 4 ? r.u32() : undefined;
      const existence = r.bool() ? { label: label() } : {};
      const fields = new Map<number, ProjectedColumn | undefined>();
      r.list(() => {
        const id = r.u32();
        if (fields.has(id)) throw new TypeError("Duplicate column");
        const form = r.u8();
        if (form === 0) return fields.set(id, undefined);
        if (form === 3 || form === 4) {
          const text = utf8.decode(r.blob());
          if (text.length > MAX_TEXT_UNITS) {
            throw new RangeError("Oversized text field");
          }
          return fields.set(id, {
            wrapped: form === 4,
            value: { kind: "text", value: text },
            labels: [label()],
          });
        }
        if (form > 2) throw new TypeError("Invalid column form");
        const state = r.u8();
        if (state > 2) throw new TypeError("Invalid column state");
        const unavailable = state === 2
          ? unavailableReasons[r.u8()]
          : undefined;
        if (state === 2 && !unavailable) throw new TypeError("Invalid reason");
        const value = state !== 2 && r.bool() ? readValue(r) : undefined;
        const labels = form === 2 ? [label()] : r.list(label);
        if (unavailable && labels.length !== 1) {
          throw new TypeError("Expected the label of a reason");
        }
        let previousRow: Bytes | undefined;
        const references = form === 1
          ? r.list(() => {
            const row = r.bytes(32);
            if (previousRow && compareBytes(previousRow, row) >= 0) {
              throw new TypeError("Row references must be strictly increasing");
            }
            previousRow = row;
            r.u32();
            return row;
          })
          : undefined;
        return fields.set(id, {
          wrapped: state === 1,
          ...(value ? { value } : {}),
          ...(unavailable ? { unavailable } : {}),
          ...(references?.length ? { references } : {}),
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
    if (edit.kind === "reason") throw new TypeError("Unexpected list reason");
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

/** Mixed frames put row bindings before browser policies and row deltas last. */
function mixedIdentifiers(message: FirstMessage | FrameMessage, rows: boolean) {
  if (message.kind !== "frame" || !message.identifiers.length) return;
  const { identifiers, deltas } = message;
  // A flat row frame can use the marker as its first subscription ID.
  if (
    rows && deltas[0]?.subId === mixedFrame &&
    identifiers.length === deltas.length * rowBindingBytes
  ) return;
  const r = new FrameReader(identifiers, "payload");
  if (r.u32() !== mixedFrame) return;
  const count = r.u32();
  // The browser driver passes every binding but only the deltas of its
  // own subscription. Only the row client sees the complete delta list.
  if (count === 0 || (rows && count > deltas.length)) {
    throw new TypeError("Invalid row binding count");
  }
  return {
    count,
    bindings: r.bytes(count * rowBindingBytes),
    policies: r.rest(),
  };
}

/** Refuses a stale description before reading any values. */
export function decodeRows(
  message: FirstMessage | FrameMessage,
  subId: number,
  description: Described,
): RowDelivery {
  const mixed = mixedIdentifiers(message, true);
  const bindings = mixed?.bindings ?? message.identifiers;
  const subs = message.kind === "first"
    ? [message.subId]
    : message.deltas.map((d) => d.subId);
  const start = mixed ? subs.length - mixed.count : 0;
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

export interface MountAddress {
  parent: number;
  step: PatternStep;
  plan: string;
}

export type DeliveredMount =
  | number
  | { parent: number; index: number }
  | MountAddress & {
    windows: ReturnType<typeof readWindows>;
  };

/** Skips a subscription parameter before its browser policy. */
function parameter(r: FrameReader, depth = 0): void {
  if (depth >= 32) throw new RangeError("Too many nested parameters");
  switch (r.u8()) {
    case 0:
    case 6:
    case 27:
      return;
    case 1:
      r.bool();
      return;
    case 2:
    case 3:
      r.u64();
      return;
    case 4:
      r.text();
      return;
    case 5:
      r.blob();
      return;
    case 8:
      r.list(() => parameter(r, depth + 1));
      return;
    case 9:
      r.list(() => {
        r.u32();
        parameter(r, depth + 1);
      });
      return;
    default:
      throw new TypeError("Invalid subscription parameter");
  }
}

/** Reads the checked windows inside a browser policy, in delivery order. */
function mountedWindows(r: FrameReader): DeliveredMount[] {
  // Position, time, partition, evidence, bindings and floors precede
  // the optional policy tables in abi/src/browser/server.rs.
  r.bytes(3 * 8 + 4);
  r.blob();
  r.list(() => r.bytes(8));
  r.list(() => {
    r.u32();
    r.blob();
  });
  // Reserved input counts introduce the viewer role, space members,
  // undrawn slots, removed rows and mounted views, in that order.
  let count = r.u32();
  if (count === 0xffff_fffe) {
    r.u8();
    count = r.u32();
  }
  if (count === 0xffff_fffd) {
    r.list(() => {
      r.bytes(33);
      if (r.bool()) r.bytes(32);
    });
    count = r.u32();
  }
  if (count === 0xffff_fffc) {
    r.list(() => r.bytes(44));
    count = r.u32();
  }
  if (count === 0xffff_fffb) {
    r.list(() => r.bytes(32));
    count = r.u32();
  }
  const mounts = count === 0xffff_ffff
    ? r.list(() => {
      const parent = r.u32();
      if (parent === 0xffff_ffff) return r.u32();
      if (parent === 0xffff_fffe) return { parent: r.u32(), index: r.u32() };
      const step = {
        template: r.u32(),
        row: r.bytes(32).toHex(),
        slot: r.u32(),
      };
      r.bytes(32);
      const plan = r.bytes(32).toHex();
      r.u32();
      return { parent, step, plan, windows: readWindows(r) };
    })
    : [];
  if (count === 0xffff_ffff) count = r.u32();
  r.bytes(count * 12); // Input, relation and field numbers.
  return mounts;
}

/** Returns the mounts replaced by this delivery, by subscription. */
export function reviewMounts(message: FirstMessage | FrameMessage) {
  const bytes = mixedIdentifiers(message, false)?.policies ??
    message.identifiers;
  const result = new Map<number, DeliveredMount[]>();
  if (!bytes.length) return result;
  const r = new FrameReader(bytes, "payload");
  if (message.kind === "first") {
    r.identifier();
    r.text();
    r.identifier();
    r.identifier(true);
    r.bytes(36);
    r.list(() => parameter(r));
    if (r.bool()) r.bytes(32);
    if (r.bool()) r.u32();
    result.set(message.subId, mountedWindows(r));
  } else {
    r.list(() => result.set(r.u32(), mountedWindows(r)));
  }
  return result;
}
